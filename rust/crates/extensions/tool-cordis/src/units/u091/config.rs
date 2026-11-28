//! Live plugin Config discovery projected from the running Loader tree.
//!
//! The Rust plugin Loader and native Schemastery projector are separate
//! migration lanes. This module implements all behavior owned by
//! `tool-cordis` — entry status selection, exact query validation, paging,
//! package lookup, document shape, and failures — against narrow facades for
//! those two lanes.

use crate::units::u091::inspect::{
    InspectError, InspectErrorCode, ToolArgsError, ToolContextUnavailableError,
};
use async_trait::async_trait;
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// `schema`: the running plugin declares a native Schemastery Config; `absent`: it runs without one.
/// `unsupported`: its Config is not a native Schemastery graph; `tree`: a Loader carrier whose
/// `config` is a child entry list; `inactive`: the entry is disabled, never imported, or disposed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigStatus {
    Schema,
    Absent,
    Unsupported,
    Tree,
    Inactive,
}

impl ConfigStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Schema => "schema",
            Self::Absent => "absent",
            Self::Unsupported => "unsupported",
            Self::Tree => "tree",
            Self::Inactive => "inactive",
        }
    }
}

/// Config runtime state projected by the owning Loader lane.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryConfigState {
    /// No runtime Config object exists.
    Absent,
    /// A Config object exists but is not a native Schemastery graph.
    Unsupported,
    /// A native Schemastery graph. The cross-lane representation is opaque to
    /// this unit and passed through to the projector unchanged.
    Native(Value),
}

/// Immutable snapshot of one Loader entry as needed by Config inspection.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLoaderEntry {
    /// Loader entry id, unique across nested include trees (`parent:child`).
    pub id: String,
    /// Tree-local id that profile patches address.
    pub patch_id: String,
    /// Plugin package or carrier name.
    pub name: String,
    /// Whether this is a `cordis:group` or `cordis:include` carrier.
    pub is_tree: bool,
    /// Whether the entry has a live fiber and is not disabled.
    pub fiber_live: bool,
    /// Runtime Config state observed on the fiber.
    pub config: EntryConfigState,
}

impl LiveLoaderEntry {
    fn status(&self) -> ConfigStatus {
        if self.is_tree {
            return ConfigStatus::Tree;
        }
        if !self.fiber_live {
            return ConfigStatus::Inactive;
        }
        match self.config {
            EntryConfigState::Absent => ConfigStatus::Absent,
            EntryConfigState::Unsupported => ConfigStatus::Unsupported,
            EntryConfigState::Native(_) => ConfigStatus::Schema,
        }
    }
}

/// Narrow facade implemented by the Rust Loader integration lane.
pub trait LiveLoaderFacade: Send + Sync {
    /// Entries in live Loader tree order.
    fn entries(&self) -> Vec<LiveLoaderEntry>;

    /// Resolve the package directory behind one entry's plugin name through the
    /// profile package lookup. Returning `None` omits the field exactly as the
    /// TypeScript projection does.
    fn package_dir(&self, entry: &LiveLoaderEntry) -> Option<String>;
}

/// One Config projection produced by the app-boot lane without executing
/// validators or transform callbacks.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeConfigProjection {
    /// Object-form root schema, positioned inside the final document.
    pub schema: Value,
    /// Shared `$defs` generated for recursive and reused nodes.
    pub definitions: Map<String, Value>,
    /// Whether omission is accepted; `None` is the explicit `unknown` tri-state.
    pub accepts_missing: Option<bool>,
    /// Explicit projection limitations.
    pub limitations: Vec<String>,
}

/// Cross-lane native Config projector facade.
#[async_trait]
pub trait ConfigSchemaProjector: Send + Sync {
    /// Project one trusted native Config graph. Implementations must not execute
    /// plugin validators or transform callbacks.
    async fn project(&self, native: &Value, prefix: &str)
    -> Result<NativeConfigProjection, String>;
}

/// Inert representation definition of a YAML `!!js` scalar.
pub fn loader_expression_schema() -> Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA
        .get_or_init(|| {
            serde_json::json!({
                "type": "object",
                "properties": { "__jsExpr": { "type": "string" } },
                "required": ["__jsExpr"],
                "description": "Inert representation of a YAML !!js scalar from the Cordis entry-list parser. Its result is evaluated and validated only at runtime. Extra marker-object fields are ignored by interpolation."
            })
        })
        .clone()
}

const DEFAULT_LIMIT: usize = 25;
const MAX_LIMIT: usize = 100;

/// Model-supplied query fields, validated at the tool JSON boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigQuery {
    pub entry: Option<String>,
    pub name: Option<String>,
    pub offset: usize,
    pub limit: usize,
}

/// JavaScript `Number.isInteger` for a JSON number: integer-valued finite
/// numbers of any magnitude qualify, including integral doubles beyond the
/// `i64` range such as `1e300`.
fn json_is_integer(value: &Value) -> bool {
    let Value::Number(number) = value else {
        return false;
    };
    if number.as_i64().is_some() || number.as_u64().is_some() {
        return true;
    }
    match number.as_f64() {
        Some(floating) => floating.is_finite() && floating.fract() == 0.0,
        None => false,
    }
}

/// Lossless `usize` conversion saturating integral doubles beyond the address
/// range; a saturated offset pages past every real entry list exactly as the
/// oracle's unbounded float arithmetic does.
fn json_integer_usize(value: &Value) -> Option<usize> {
    let Value::Number(number) = value else {
        return None;
    };
    if let Some(integer) = number.as_i64() {
        return usize::try_from(integer).ok();
    }
    if let Some(unsigned) = number.as_u64() {
        return usize::try_from(unsigned).ok();
    }
    let floating = number.as_f64()?;
    if floating >= 0.0 {
        // Rust float-to-integer casts saturate, so integral doubles beyond the
        // `usize` range pin to `usize::MAX` exactly as unbounded float paging
        // runs past every real entry list, and `-0.0` becomes `0`.
        Some(floating as usize)
    } else {
        None
    }
}

fn json_integer(value: &Value) -> Option<i64> {
    let Value::Number(number) = value else {
        return None;
    };
    if let Some(integer) = number.as_i64() {
        return Some(integer);
    }
    if let Some(unsigned) = number.as_u64() {
        return i64::try_from(unsigned).ok();
    }
    let floating = number.as_f64()?;
    if floating.is_finite()
        && floating.fract() == 0.0
        && floating >= i64::MIN as f64
        && floating <= i64::MAX as f64
    {
        Some(floating as i64)
    } else {
        None
    }
}

/// Parse the optional query object exactly as the oracle does: non-object input
/// is the empty query, `null` numeric fields fall back through nullish
/// coalescing, and text fields must be non-empty strings when present.
pub fn parse_query(input: Option<&Value>) -> Result<ConfigQuery, ToolArgsError> {
    let empty = Map::new();
    let fields = match input {
        Some(Value::Object(map)) => map,
        _ => &empty,
    };
    let text = |key: &str| -> Result<Option<String>, ToolArgsError> {
        let Some(value) = fields.get(key) else {
            return Ok(None);
        };
        match value {
            Value::String(text) if !text.is_empty() => Ok(Some(text.clone())),
            _ => Err(ToolArgsError::new([format!(
                "{key} must be a non-empty string"
            )])),
        }
    };
    let offset_value = fields.get("offset").filter(|value| !value.is_null());
    let limit_value = fields.get("limit").filter(|value| !value.is_null());
    let offset = match offset_value {
        None => 0,
        Some(value) => {
            // The oracle accepts integer-valued doubles of any magnitude, such
            // as `1e300`; conversion below saturates them past every real page.
            let non_negative = value.as_f64().is_some_and(|number| number >= 0.0);
            if json_is_integer(value) && non_negative {
                json_integer_usize(value).expect("non-negative integer-valued numbers convert")
            } else {
                return Err(ToolArgsError::new([
                    "offset must be a non-negative integer",
                ]));
            }
        }
    };
    let limit = match limit_value {
        None => DEFAULT_LIMIT,
        Some(value) => match json_integer(value) {
            Some(integer) if integer >= 1 && integer <= MAX_LIMIT as i64 => integer as usize,
            _ => {
                return Err(ToolArgsError::new([format!(
                    "limit must be an integer from 1 to {MAX_LIMIT}"
                )]));
            }
        },
    };
    Ok(ConfigQuery {
        entry: text("entry")?,
        name: text("name")?,
        offset,
        limit,
    })
}

fn object(fields: impl IntoIterator<Item = (impl Into<String>, Value)>) -> Value {
    let mut map = Map::new();
    for (key, value) in fields {
        map.insert(key.into(), value);
    }
    Value::Object(map)
}

fn listing(entry: &LiveLoaderEntry) -> Value {
    object([
        ("id", Value::String(entry.id.clone())),
        ("patchId", Value::String(entry.patch_id.clone())),
        ("name", Value::String(entry.name.clone())),
        ("status", Value::String(entry.status().as_str().to_owned())),
    ])
}

/// Failure produced by live Config inspection.
#[derive(Debug, thiserror::Error)]
pub enum LiveConfigError {
    #[error(transparent)]
    ContextUnavailable(#[from] ToolContextUnavailableError),
    #[error(transparent)]
    Args(#[from] ToolArgsError),
    #[error(transparent)]
    Inspect(#[from] InspectError),
    /// The cross-lane native projector rejected the schema graph.
    #[error("{0}")]
    Projection(String),
}

/// Answer the `Config.listConfigs` inspect query from the live Loader tree.
pub async fn query_live_config(
    loader: Option<&dyn LiveLoaderFacade>,
    projector: &dyn ConfigSchemaProjector,
    input: Option<&Value>,
) -> Result<Value, LiveConfigError> {
    let loader = loader.ok_or_else(|| {
        ToolContextUnavailableError::new(
            "Config inspection requires the Loader that mounted this profile; this Host was composed without one",
        )
    })?;
    let query = parse_query(input)?;
    let entries = loader.entries();
    if query.entry.is_none() {
        let matching: Vec<&LiveLoaderEntry> = entries
            .iter()
            .filter(|candidate| {
                query
                    .name
                    .as_ref()
                    .is_none_or(|name| candidate.name == *name)
            })
            .collect();
        let page: Vec<Value> = matching
            .iter()
            .skip(query.offset)
            .take(query.limit)
            .map(|entry| listing(entry))
            .collect();
        let end = query.offset.saturating_add(page.len());
        return Ok(object([
            ("entries", Value::Array(page)),
            (
                "total",
                Value::Number(serde_json::Number::from(matching.len())),
            ),
            (
                "nextOffset",
                if end < matching.len() {
                    Value::Number(serde_json::Number::from(end))
                } else {
                    Value::Null
                },
            ),
        ]));
    }

    let wanted = query.entry.as_deref().expect("checked above");
    let entry = entries
        .iter()
        .find(|candidate| candidate.id == wanted)
        .ok_or_else(|| {
            InspectError::new(
                format!(
                    "unknown entry id {}",
                    serde_json::to_string(wanted).expect("string serialization cannot fail")
                ),
                InspectErrorCode::TargetNotFound,
            )
        })?;
    let mut listed = match listing(entry) {
        Value::Object(map) => map,
        _ => unreachable!("listing is always an object"),
    };
    if let Some(package_dir) = loader.package_dir(entry) {
        listed.insert("packageDir".to_owned(), Value::String(package_dir));
    }
    let EntryConfigState::Native(native) = &entry.config else {
        return Ok(Value::Object(listed));
    };
    let projection = projector
        .project(native, "config")
        .await
        .map_err(LiveConfigError::Projection)?;

    let mut defs = projection.definitions;
    defs.insert("loaderExpression".to_owned(), loader_expression_schema());
    let mut document = Map::new();
    document.insert(
        "$schema".to_owned(),
        Value::String("https://json-schema.org/draft/2020-12/schema".to_owned()),
    );
    document.insert("$defs".to_owned(), Value::Object(defs));
    // The oracle spreads the root schema into the document with JavaScript
    // object-spread semantics: object schemas contribute their entries in
    // order, overriding earlier keys in place; arrays contribute indexed keys;
    // every other value contributes nothing.
    match projection.schema {
        Value::Object(schema) => {
            for (key, value) in schema {
                document.insert(key, value);
            }
        }
        Value::Array(entries) => {
            for (index, value) in entries.into_iter().enumerate() {
                document.insert(index.to_string(), value);
            }
        }
        _ => {}
    }

    listed.insert(
        "acceptsMissing".to_owned(),
        match projection.accepts_missing {
            Some(value) => Value::Bool(value),
            None => Value::String("unknown".to_owned()),
        },
    );
    listed.insert(
        "limitations".to_owned(),
        Value::Array(
            projection
                .limitations
                .into_iter()
                .map(Value::String)
                .collect(),
        ),
    );
    listed.insert("schema".to_owned(), Value::Object(document));
    Ok(Value::Object(listed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct EmptyProjector;

    #[async_trait]
    impl ConfigSchemaProjector for EmptyProjector {
        async fn project(
            &self,
            _native: &Value,
            _prefix: &str,
        ) -> Result<NativeConfigProjection, String> {
            Ok(NativeConfigProjection {
                schema: json!({"type":"object"}),
                definitions: Map::new(),
                accepts_missing: Some(true),
                limitations: vec![],
            })
        }
    }

    struct Loader(Vec<LiveLoaderEntry>);

    impl LiveLoaderFacade for Loader {
        fn entries(&self) -> Vec<LiveLoaderEntry> {
            self.0.clone()
        }

        fn package_dir(&self, entry: &LiveLoaderEntry) -> Option<String> {
            Some(format!("/pkg/{}", entry.name))
        }
    }

    fn entry(id: &str, name: &str, config: EntryConfigState) -> LiveLoaderEntry {
        LiveLoaderEntry {
            id: id.to_owned(),
            patch_id: id.to_owned(),
            name: name.to_owned(),
            is_tree: false,
            fiber_live: true,
            config,
        }
    }

    #[test]
    fn parses_defaults_and_validates_bounds() {
        assert_eq!(
            parse_query(None).unwrap(),
            ConfigQuery {
                entry: None,
                name: None,
                offset: 0,
                limit: 25
            }
        );
        assert!(parse_query(Some(&json!({"offset": -1}))).is_err());
        assert!(parse_query(Some(&json!({"limit": 101}))).is_err());
        assert!(parse_query(Some(&json!({"limit": 0}))).is_err());
        assert!(parse_query(Some(&json!({"entry": ""}))).is_err());
        assert_eq!(
            parse_query(Some(&json!({"limit": 0})))
                .unwrap_err()
                .to_string(),
            "invalid arguments: limit must be an integer from 1 to 100"
        );
        assert_eq!(
            parse_query(Some(&json!({"offset": -1})))
                .unwrap_err()
                .to_string(),
            "invalid arguments: offset must be a non-negative integer"
        );
        assert_eq!(
            parse_query(Some(&json!({"name": ""})))
                .unwrap_err()
                .to_string(),
            "invalid arguments: name must be a non-empty string"
        );
    }

    #[test]
    fn numeric_fields_follow_nullish_and_integer_semantics() {
        // Nullish coalescing treats explicit nulls as absent.
        assert_eq!(
            parse_query(Some(&json!({"offset": null, "limit": null}))).unwrap(),
            ConfigQuery {
                entry: None,
                name: None,
                offset: 0,
                limit: 25
            }
        );
        // Integer-valued doubles are integers, including magnitudes beyond the
        // i64 range; the offset saturates past every real entry list.
        let huge = parse_query(Some(&json!({"offset": 1e300}))).unwrap();
        assert_eq!(huge.offset, usize::MAX);
        assert_eq!(
            parse_query(Some(&json!({"offset": 5.0}))).unwrap().offset,
            5
        );
        // Fractional and non-numeric offsets are not integers.
        assert!(parse_query(Some(&json!({"offset": 0.5}))).is_err());
        assert!(parse_query(Some(&json!({"offset": "1"}))).is_err());
        assert!(parse_query(Some(&json!({"limit": true}))).is_err());
    }

    #[tokio::test]
    async fn huge_offset_pages_empty_without_overflow() {
        let loader = Loader(vec![entry("a", "one", EntryConfigState::Absent)]);
        let value = query_live_config(
            Some(&loader),
            &EmptyProjector,
            Some(&json!({"offset": 1e300, "limit": 1})),
        )
        .await
        .unwrap();
        assert_eq!(value["entries"], json!([]));
        assert_eq!(value["total"], 1);
        assert_eq!(value["nextOffset"], Value::Null);
    }

    #[tokio::test]
    async fn directory_pages_and_filters() {
        let loader = Loader(vec![
            entry("a", "one", EntryConfigState::Absent),
            entry("b", "two", EntryConfigState::Unsupported),
            entry("c", "two", EntryConfigState::Absent),
        ]);
        let value = query_live_config(
            Some(&loader),
            &EmptyProjector,
            Some(&json!({"name":"two","offset":1,"limit":1})),
        )
        .await
        .unwrap();
        assert_eq!(value["total"], 2);
        assert_eq!(value["nextOffset"], Value::Null);
        assert_eq!(value["entries"][0]["id"], "c");
    }

    #[tokio::test]
    async fn exact_native_entry_includes_schema_document() {
        let loader = Loader(vec![entry(
            "a",
            "one",
            EntryConfigState::Native(json!({"type":"string"})),
        )]);
        let value = query_live_config(Some(&loader), &EmptyProjector, Some(&json!({"entry":"a"})))
            .await
            .unwrap();
        assert_eq!(value["status"], "schema");
        assert_eq!(value["packageDir"], "/pkg/one");
        assert_eq!(value["acceptsMissing"], true);
        assert!(value["schema"]["$defs"]["loaderExpression"].is_object());
    }
}
