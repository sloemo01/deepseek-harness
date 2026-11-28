//! First-party Host inspect providers registered by the Cordis tool package.

use super::config::{
    ConfigSchemaProjectorFactory, LiveConfigError, LiveLoaderFacade, query_live_config,
};
use super::errors::{InspectError, ProviderQueryError};
use super::facades::{
    AbortSignal, AgentHandle, CordisInspectMethodManifest, CordisInspectProviderManifest,
};
use crate::units::u091::catalog::{event_api, query_event_api, query_service_api, service_api};
use serde_json::{Map, Value};
use std::{future::Future, pin::Pin, sync::Arc};

/// Boxed provider operation.
pub type ProviderFuture = Pin<Box<dyn Future<Output = Result<Value, ProviderQueryError>> + Send>>;

/// Context supplied to a Host inspect query.
#[derive(Clone)]
pub struct HostInspectQueryContext {
    /// Agent whose scoped runtime is being inspected.
    pub agent: AgentHandle,
    /// Tool-call cancellation.
    pub signal: AbortSignal,
}

/// Host registration retained beside its serializable manifest.
#[derive(Clone)]
pub struct HostCordisInspectProviderRegistration {
    /// Provider and explicit query directory.
    pub manifest: CordisInspectProviderManifest,
    /// Execute one declared read-only method.
    pub query:
        Arc<dyn Fn(String, Option<Value>, HostInspectQueryContext) -> ProviderFuture + Send + Sync>,
}

impl std::fmt::Debug for HostCordisInspectProviderRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostCordisInspectProviderRegistration")
            .field("manifest", &self.manifest)
            .finish_non_exhaustive()
    }
}

fn object(fields: impl IntoIterator<Item = (impl Into<String>, Value)>) -> Value {
    let mut map = Map::new();
    for (key, value) in fields {
        map.insert(key.into(), value);
    }
    Value::Object(map)
}

fn empty_input() -> Value {
    serde_json::json!({"type":"object","properties":{},"additionalProperties":false})
}

fn any_output() -> Value {
    serde_json::json!({"description":"JSON data owned by this inspect provider."})
}

fn exact_input(field: &str, description: &str) -> Value {
    object([
        ("type", Value::String("object".to_owned())),
        (
            "properties",
            object([(
                field,
                object([
                    ("type", Value::String("string".to_owned())),
                    ("description", Value::String(description.to_owned())),
                ]),
            )]),
        ),
        ("additionalProperties", Value::Bool(false)),
    ])
}

fn read_exact(input: Option<&Value>, field: &str) -> Option<String> {
    let Value::Object(map) = input? else {
        return None;
    };
    match map.get(field) {
        Some(Value::String(value)) => Some(value.clone()),
        _ => None,
    }
}

fn registration(
    id: &str,
    description: &str,
    method: &str,
    query: Arc<dyn Fn(Option<Value>) -> ProviderFuture + Send + Sync>,
    input_schema: Value,
    output_schema: Value,
) -> HostCordisInspectProviderRegistration {
    let expected = method.to_owned();
    let provider_id = id.to_owned();
    HostCordisInspectProviderRegistration {
        manifest: CordisInspectProviderManifest {
            id: id.to_owned(),
            description: description.to_owned(),
            methods: vec![CordisInspectMethodManifest {
                name: method.to_owned(),
                description: description.to_owned(),
                input_schema,
                output_schema,
            }],
        },
        query: Arc::new(move |requested, input, _context| {
            let expected = expected.clone();
            let provider_id = provider_id.clone();
            let query = query.clone();
            Box::pin(async move {
                if requested != expected {
                    return Err(InspectError::unknown_method(&provider_id, &requested).into());
                }
                query(input).await
            })
        }),
    }
}

fn sync_registration(
    id: &str,
    description: &str,
    method: &str,
    query: impl Fn(Option<Value>) -> Result<Value, ProviderQueryError> + Send + Sync + 'static,
    input_schema: Value,
    output_schema: Value,
) -> HostCordisInspectProviderRegistration {
    let query = Arc::new(query);
    registration(
        id,
        description,
        method,
        Arc::new(move |input| {
            let query = query.clone();
            Box::pin(async move { query(input) })
        }),
        input_schema,
        output_schema,
    )
}

/// Cross-lane runtime dependencies consumed by the first-party providers.
pub struct HostInspectProviderDeps {
    /// Dynamic Loader lookup. The TypeScript provider closes over `ctx` and reads
    /// `ctx.get('loader')` when a query executes, not when providers are mounted.
    pub loader_lookup: Arc<dyn Fn() -> Option<Arc<dyn LiveLoaderFacade>> + Send + Sync>,
    /// Invocation-local native Config schema projector factory. Projectors must
    /// not execute validators or transforms.
    pub projector_factory: Arc<dyn ConfigSchemaProjectorFactory>,
    /// Exact running DSH version supplier.
    pub runtime_version: Arc<dyn Fn() -> String + Send + Sync>,
    /// Tool schemas visible to one opaque Agent object.
    pub tool_schemas: Arc<dyn Fn(&AgentHandle) -> Value + Send + Sync>,
}

impl HostInspectProviderDeps {
    /// Constructor for tests and adapters with a fixed Loader facade.
    pub fn fixed_loader(
        loader: Option<Arc<dyn LiveLoaderFacade>>,
        projector_factory: Arc<dyn ConfigSchemaProjectorFactory>,
        runtime_version: Arc<dyn Fn() -> String + Send + Sync>,
        tool_schemas: Arc<dyn Fn(&AgentHandle) -> Value + Send + Sync>,
    ) -> Self {
        Self {
            loader_lookup: Arc::new(move || loader.clone()),
            projector_factory,
            runtime_version,
            tool_schemas,
        }
    }
}

fn catalog_error(error: impl std::fmt::Display) -> ProviderQueryError {
    ProviderQueryError::Plain(error.to_string())
}

fn live_config_error(error: LiveConfigError) -> ProviderQueryError {
    match error {
        LiveConfigError::Inspect(error) => error.into(),
        LiveConfigError::Args(error) => error.into(),
        LiveConfigError::ContextUnavailable(error) => error.into(),
        LiveConfigError::Projection(message) => ProviderQueryError::Plain(message),
    }
}

/// Construct Host providers over generated catalogs, evaluator declarations,
/// and live Tool scope.
pub fn host_inspect_providers(
    deps: HostInspectProviderDeps,
) -> Vec<HostCordisInspectProviderRegistration> {
    let service_input = exact_input(
        "service",
        "Exact Service key. Omit it for the compact Service and method-signature directory.",
    );
    let event_input = exact_input(
        "event",
        "Exact Event name. Omit it for the compact Event and listener-signature directory.",
    );
    let service_output = serde_json::json!({
        "description": "Compact Service directory, or one exact Service contract with only its referenced type declarations."
    });
    let event_output = serde_json::json!({
        "description": "Compact Event directory, or one exact Event contract with only its referenced type declarations."
    });
    let config_input = serde_json::json!({
        "type": "object",
        "properties": {
            "entry": { "type": "string", "description": "Exact Loader entry id from the directory; returns that entry's projected Config schema." },
            "name": { "type": "string", "description": "Exact plugin package name; limits the directory to its entries." },
            "offset": { "type": "number", "description": "Zero-based directory offset; defaults to 0." },
            "limit": { "type": "number", "description": "Directory page size, from 1 to 100; defaults to 25." }
        },
        "additionalProperties": false
    });
    let config_output = serde_json::json!({
        "description": "One directory page of live entries with patch ids, Config status, total, and nextOffset, or one entry's projected JSON Schema with shared definitions, omission acceptance, and projection limitations."
    });
    let runtime_output = serde_json::json!({
        "description": "Object whose version field is the exact running DSH version."
    });

    let service = sync_registration(
        "Service",
        "Progressive Host Service discovery: compact capability/signature directory, then one exact coding contract.",
        "listService",
        |input| {
            query_service_api(
                read_exact(input.as_ref(), "service").as_deref(),
                service_api(),
            )
            .map_err(catalog_error)
        },
        service_input,
        service_output,
    );

    let host_events: Vec<_> = event_api()
        .iter()
        .filter(|event| !event.name.starts_with("cordis/"))
        .cloned()
        .collect();
    let event = sync_registration(
        "Event",
        "Progressive Host Event discovery: compact listener directory, then one exact event contract.",
        "listEvents",
        move |input| {
            query_event_api(read_exact(input.as_ref(), "event").as_deref(), &host_events)
                .map_err(catalog_error)
        },
        event_input,
        event_output,
    );

    let loader_lookup = deps.loader_lookup;
    let projector_factory = deps.projector_factory;
    let config_query = Arc::new(move |input: Option<Value>| -> ProviderFuture {
        let loader_lookup = loader_lookup.clone();
        let projector_factory = projector_factory.clone();
        Box::pin(async move {
            let loader = loader_lookup();
            query_live_config(
                loader.as_deref(),
                projector_factory.as_ref(),
                input.as_ref(),
            )
            .await
            .map_err(live_config_error)
        })
    });
    let config = registration(
        "Config",
        "Progressive live plugin Config discovery: paged entry directory with schema status, then one entry's exact JSON Schema.",
        "listConfigs",
        config_query,
        config_input,
        config_output,
    );

    let runtime_version = deps.runtime_version;
    let runtime = sync_registration(
        "Runtime",
        "Running DSH version, the version that plugin engines.dsh ranges and DSH peer dependencies are checked against.",
        "getVersion",
        move |_input| {
            let version = runtime_version();
            Ok(object([("version", Value::String(version))]))
        },
        empty_input(),
        runtime_output,
    );

    let tool_schemas = deps.tool_schemas;
    let tool_query = Arc::new(
        move |requested: String,
              _input: Option<Value>,
              context: HostInspectQueryContext|
              -> ProviderFuture {
            let tool_schemas = tool_schemas.clone();
            Box::pin(async move {
                if requested != "listTools" {
                    return Err(InspectError::unknown_method("Tool", &requested).into());
                }
                Ok(object([("tools", tool_schemas(&context.agent))]))
            })
        },
    );
    let tool = HostCordisInspectProviderRegistration {
        manifest: CordisInspectProviderManifest {
            id: "Tool".to_owned(),
            description:
                "Tools visible to the requesting Agent, including scoped and dynamic registrations."
                    .to_owned(),
            methods: vec![CordisInspectMethodManifest {
                name: "listTools".to_owned(),
                description: "Return every Tool schema currently callable by this Agent."
                    .to_owned(),
                input_schema: empty_input(),
                output_schema: any_output(),
            }],
        },
        query: tool_query,
    };

    vec![service, event, config, runtime, tool]
}

/// Convert provider failures to the error kind the future registry adapter must
/// preserve. This helper documents the boundary without performing the
/// host-runner lane's own input/output validation.
pub fn provider_failure_is_harness(error: &ProviderQueryError) -> bool {
    error.harness_code().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u101a::config::{
        AcceptsMissing, ConfigSchemaProjector, LiveLoaderEntry, NativeConfigProjection,
        NativeConfigSchema, SharedConfigSchemaProjectorFactory,
    };
    use crate::units::u101a::errors::{ToolArgsError, ToolContextUnavailableError};
    use async_trait::async_trait;

    struct Projector;

    #[async_trait]
    impl ConfigSchemaProjector for Projector {
        async fn project(
            &self,
            _native: &NativeConfigSchema,
            _prefix: &str,
        ) -> Result<NativeConfigProjection, String> {
            Ok(NativeConfigProjection {
                schema: Map::from_iter([("type".to_owned(), Value::String("object".to_owned()))]),
                definitions: Map::new(),
                accepts_missing: AcceptsMissing::Unknown,
                limitations: vec![],
            })
        }
    }

    struct EmptyLoader;

    impl LiveLoaderFacade for EmptyLoader {
        fn entries(&self) -> Vec<LiveLoaderEntry> {
            vec![]
        }

        fn package_dir(&self, _entry: &LiveLoaderEntry) -> Option<String> {
            None
        }
    }

    fn deps() -> HostInspectProviderDeps {
        deps_with_loader(None)
    }

    fn deps_with_loader(loader: Option<Arc<dyn LiveLoaderFacade>>) -> HostInspectProviderDeps {
        HostInspectProviderDeps::fixed_loader(
            loader,
            Arc::new(SharedConfigSchemaProjectorFactory::new(Arc::new(Projector))),
            Arc::new(|| "1.2.3".to_owned()),
            Arc::new(|_agent| serde_json::json!([{"name":"demo"}])),
        )
    }

    fn context() -> HostInspectQueryContext {
        HostInspectQueryContext {
            agent: Arc::new(()),
            signal: AbortSignal::new(),
        }
    }

    #[tokio::test]
    async fn providers_have_exact_ids_and_runtime_answer() {
        let providers = host_inspect_providers(deps());
        assert_eq!(
            providers
                .iter()
                .map(|provider| provider.manifest.id.as_str())
                .collect::<Vec<_>>(),
            ["Service", "Event", "Config", "Runtime", "Tool"]
        );
        let runtime = &providers[3];
        let value = (runtime.query)("getVersion".to_owned(), None, context())
            .await
            .unwrap();
        assert_eq!(value["version"], "1.2.3");
    }

    #[tokio::test]
    async fn unknown_methods_are_typed() {
        let providers = host_inspect_providers(deps());
        for index in [0, 3, 4] {
            let error = (providers[index].query)("undeclared".to_owned(), None, context())
                .await
                .unwrap_err();
            assert_eq!(
                error.harness_code(),
                Some(super::super::errors::InspectErrorCode::MethodNotFound.as_str())
            );
        }
    }

    #[tokio::test]
    async fn catalog_misses_remain_plain_failures_for_registry_wrapping() {
        let providers = host_inspect_providers(deps());
        let error = (providers[0].query)(
            "listService".to_owned(),
            Some(serde_json::json!({"service":"missing"})),
            context(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.harness_code(), None);
        assert_eq!(error.to_string(), "no catalogued Service named \"missing\"");
    }

    #[tokio::test]
    async fn config_without_loader_preserves_context_error_code() {
        let providers = host_inspect_providers(deps());
        let error = (providers[2].query)("listConfigs".to_owned(), None, context())
            .await
            .unwrap_err();
        assert_eq!(
            error.harness_code(),
            Some(ToolContextUnavailableError::CODE)
        );
        assert!(error.to_string().contains("requires the Loader"));
    }

    #[tokio::test]
    async fn malformed_config_input_preserves_tool_args_code() {
        let providers = host_inspect_providers(deps_with_loader(Some(Arc::new(EmptyLoader))));
        let error = (providers[2].query)(
            "listConfigs".to_owned(),
            Some(serde_json::json!({"limit":0})),
            context(),
        )
        .await
        .unwrap_err();
        assert_eq!(error.harness_code(), Some(ToolArgsError::CODE));
    }
}
