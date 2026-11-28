//! Live plugin Config discovery projected from the running Loader tree.
//!
//! The Loader and native Schemastery projector are separate migration lanes.
//! This module owns the complete tool-cordis projection behavior behind narrow,
//! documented facades for those lanes.

use super::errors::{InspectError, InspectErrorCode, ToolArgsError, ToolContextUnavailableError};
use async_trait::async_trait;
use serde_json::{Map, Value};
use std::any::Any;
use std::sync::{Arc, OnceLock};

/// Opaque native Schemastery graph observed on a live fiber.
///
/// The graph can contain functions and class instances, so it deliberately is
/// not a JSON value. The app-boot projector lane downcasts its own concrete
/// representation inside the projector implementation.
pub type NativeConfigSchema = Arc<dyn Any + Send + Sync>;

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
#[derive(Clone)]
pub enum EntryConfigState {
    /// No runtime Config object exists (including a null value).
    Absent,
    /// A Config object exists but is not a native Schemastery graph.
    Unsupported,
    /// A native Schemastery graph, passed opaquely to the projector.
    Native(NativeConfigSchema),
}

/// Immutable snapshot of one Loader entry as needed by Config inspection.
#[derive(Clone)]
pub struct LiveLoaderEntry {
    /// Loader entry id, unique across nested include trees (`parent:child`).
    pub id: String,
    /// Tree-local id that profile patches address.
    pub patch_id: String,
    /// Plugin package or carrier name.
    pub name: String,
    /// Whether this is a `cordis:group` or `cordis:include` carrier.
    pub is_tree: bool,
    /// Whether the entry has a live fiber, is not disabled, and its fiber has a uid.
    /// A plugin whose `apply` failed still has a live fiber and therefore remains inspectable.
    pub fiber_live: bool,
    /// Runtime Config state observed on the fiber.
    pub config: EntryConfigState,
}

impl LiveLoaderEntry {
    /// Exact `liveConfig` status selection from the TypeScript oracle.
    pub fn status(&self) -> ConfigStatus {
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
    /// Entries in live Loader tree order, including nested include children.
    fn entries(&self) -> Vec<LiveLoaderEntry>;

    /// Resolve the package directory behind one entry's plugin name through the
    /// profile package lookup. Returning `None` omits the field exactly as the
    /// TypeScript projection does. The implementation owns the Loader baseUrl
    /// and optional `pluginPackages` lookup.
    fn package_dir(&self, entry: &LiveLoaderEntry) -> Option<String>;
}

/// Optional Loader service handle stored under Cordis key `loader`.
#[derive(Clone)]
pub struct LiveLoaderHandle(pub Arc<dyn LiveLoaderFacade>);

impl LiveLoaderHandle {
    pub fn new(loader: Arc<dyn LiveLoaderFacade>) -> Self {
        Self(loader)
    }
}

impl std::ops::Deref for LiveLoaderHandle {
    type Target = dyn LiveLoaderFacade;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

/// Explicit omission acceptance of the projected root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptsMissing {
    Yes,
    No,
    Unknown,
}

impl AcceptsMissing {
    fn as_json(self) -> Value {
        match self {
            Self::Yes => Value::Bool(true),
            Self::No => Value::Bool(false),
            Self::Unknown => Value::String("unknown".to_owned()),
        }
    }
}

/// One Config projection produced by the app-boot lane without executing
/// validators or transform callbacks.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeConfigProjection {
    /// Object-form root schema, positioned inside the final document.
    pub schema: Map<String, Value>,
    /// Shared `$defs` generated for recursive and reused nodes.
    pub definitions: Map<String, Value>,
    /// Whether omission is accepted, with explicit `unknown` tri-state.
    pub accepts_missing: AcceptsMissing,
    /// Explicit projection limitations.
    pub limitations: Vec<String>,
}

/// Cross-lane native Config projector facade.
#[async_trait]
pub trait ConfigSchemaProjector: Send + Sync {
    /// Project one trusted native Config graph. Implementations must not execute
    /// plugin validators or transform callbacks.
    async fn project(
        &self,
        native: &NativeConfigSchema,
        prefix: &str,
    ) -> Result<NativeConfigProjection, String>;
}

/// Invocation-local projector factory matching `createConfigProjector()`.
///
/// A fresh projector carries invocation-local native-builder and validation
/// state; integration must not silently share mutable projection state across
/// independent Config queries.
#[async_trait]
pub trait ConfigSchemaProjectorFactory: Send + Sync {
    async fn create(&self) -> Result<Arc<dyn ConfigSchemaProjector>, String>;
}

/// Convenience factory for already-stateless projectors and unit tests.
pub struct SharedConfigSchemaProjectorFactory {
    projector: Arc<dyn ConfigSchemaProjector>,
}

impl SharedConfigSchemaProjectorFactory {
    pub fn new(projector: Arc<dyn ConfigSchemaProjector>) -> Self {
        Self { projector }
    }
}

#[async_trait]
impl ConfigSchemaProjectorFactory for SharedConfigSchemaProjectorFactory {
    async fn create(&self) -> Result<Arc<dyn ConfigSchemaProjector>, String> {
        Ok(self.projector.clone())
    }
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

/// JavaScript `Number.isInteger` for a JSON number, returned as a nonnegative
/// machine index when representable. Very large finite integers saturate: they
/// produce the same empty page as in JavaScript because every realistic entry
/// count is far below them.
fn nonnegative_json_integer(value: &Value) -> Option<usize> {
    let Value::Number(number) = value else {
        return None;
    };
    if let Some(unsigned) = number.as_u64() {
        return usize::try_from(unsigned).ok().or(Some(usize::MAX));
    }
    let signed = number.as_i64()?;
    if signed < 0 {
        return None;
    }
    usize::try_from(signed).ok().or(Some(usize::MAX))
}

fn finite_json_integer(value: &Value) -> Option<usize> {
    if let Some(integer) = nonnegative_json_integer(value) {
        return Some(integer);
    }
    let Value::Number(number) = value else {
        return None;
    };
    let floating = number.as_f64()?;
    if !floating.is_finite() || floating.fract() != 0.0 || floating < 0.0 {
        return None;
    }
    if floating >= usize::MAX as f64 {
        Some(usize::MAX)
    } else {
        Some(floating as usize)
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
    let offset = match fields.get("offset").filter(|value| !value.is_null()) {
        None => 0,
        Some(value) => match finite_json_integer(value) {
            Some(integer) => integer,
            None => {
                return Err(ToolArgsError::new([
                    "offset must be a non-negative integer",
                ]));
            }
        },
    };
    let limit = match fields.get("limit").filter(|value| !value.is_null()) {
        None => DEFAULT_LIMIT,
        Some(value) => match finite_json_integer(value) {
            Some(integer) if (1..=MAX_LIMIT).contains(&integer) => integer,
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
///
/// Without `entry`, this returns one directory page. With `entry`, it returns
/// that entry's status, optional package directory, omission acceptance,
/// limitations, and self-contained JSON Schema 2020-12 document.
pub async fn query_live_config(
    loader: Option<&dyn LiveLoaderFacade>,
    projector_factory: &dyn ConfigSchemaProjectorFactory,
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

    let wanted = query.entry.as_deref().expect("entry branch checked above");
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
    let projector = projector_factory
        .create()
        .await
        .map_err(LiveConfigError::Projection)?;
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
    for (key, value) in projection.schema {
        document.insert(key, value);
    }

    listed.insert(
        "acceptsMissing".to_owned(),
        projection.accepts_missing.as_json(),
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

    struct EmptyProjector;

    #[async_trait]
    impl ConfigSchemaProjector for EmptyProjector {
        async fn project(
            &self,
            _native: &NativeConfigSchema,
            prefix: &str,
        ) -> Result<NativeConfigProjection, String> {
            assert_eq!(prefix, "config");
            Ok(NativeConfigProjection {
                schema: Map::from_iter([("type".to_owned(), Value::String("object".to_owned()))]),
                definitions: Map::new(),
                accepts_missing: AcceptsMissing::Yes,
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
            (entry.name == "with-schema").then(|| format!("/pkg/{}", entry.name))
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

    fn factory() -> SharedConfigSchemaProjectorFactory {
        SharedConfigSchemaProjectorFactory::new(Arc::new(EmptyProjector))
    }

    #[test]
    fn parses_defaults_nullish_numbers_and_validates_bounds() {
        assert_eq!(
            parse_query(None).unwrap(),
            ConfigQuery {
                entry: None,
                name: None,
                offset: 0,
                limit: 25
            }
        );
        assert_eq!(
            parse_query(Some(&serde_json::json!({"offset":null,"limit":null}))).unwrap(),
            ConfigQuery {
                entry: None,
                name: None,
                offset: 0,
                limit: 25
            }
        );
        assert!(parse_query(Some(&serde_json::json!({"offset": -1}))).is_err());
        assert!(parse_query(Some(&serde_json::json!({"limit": 0}))).is_err());
        assert!(parse_query(Some(&serde_json::json!({"limit": 101}))).is_err());
        assert!(parse_query(Some(&serde_json::json!({"entry": ""}))).is_err());
    }

    #[tokio::test]
    async fn directory_pages_and_filters() {
        let loader = Loader(vec![
            entry("a", "one", EntryConfigState::Absent),
            entry("b", "two", EntryConfigState::Unsupported),
            entry("c", "two", EntryConfigState::Absent),
        ]);
        let factory = factory();
        let value = query_live_config(
            Some(&loader),
            &factory,
            Some(&serde_json::json!({"name":"two","offset":1,"limit":1})),
        )
        .await
        .unwrap();
        assert_eq!(value["total"], 2);
        assert_eq!(value["nextOffset"], Value::Null);
        assert_eq!(value["entries"][0]["id"], "c");
    }

    #[tokio::test]
    async fn exact_native_entry_includes_package_and_schema_document() {
        let loader = Loader(vec![entry(
            "a",
            "with-schema",
            EntryConfigState::Native(Arc::new(())),
        )]);
        let factory = factory();
        let value = query_live_config(
            Some(&loader),
            &factory,
            Some(&serde_json::json!({"entry":"a"})),
        )
        .await
        .unwrap();
        assert_eq!(value["status"], "schema");
        assert_eq!(value["packageDir"], "/pkg/with-schema");
        assert_eq!(value["acceptsMissing"], true);
        assert!(value["schema"]["$defs"]["loaderExpression"].is_object());
    }

    #[tokio::test]
    async fn missing_loader_and_entry_have_exact_failures() {
        let factory = factory();
        let missing = query_live_config(None, &factory, None).await.unwrap_err();
        assert!(matches!(missing, LiveConfigError::ContextUnavailable(_)));
        let loader = Loader(vec![]);
        let missing = query_live_config(
            Some(&loader),
            &factory,
            Some(&serde_json::json!({"entry":"missing"})),
        )
        .await
        .unwrap_err();
        let LiveConfigError::Inspect(error) = missing else {
            panic!("expected inspect error")
        };
        assert_eq!(error.message, "unknown entry id \"missing\"");
        assert_eq!(error.code, InspectErrorCode::TargetNotFound);
    }
}
