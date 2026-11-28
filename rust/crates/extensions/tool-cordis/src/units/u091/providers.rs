//! First-party Host inspect providers registered by the Cordis tool package.

use crate::units::u091::{
    catalog::{event_api, query_event_api, query_service_api},
    config::{ConfigSchemaProjector, LiveLoaderFacade, query_live_config},
    inspect::{
        CordisInspectMethodManifest, CordisInspectProviderManifest, HostInspectQueryContext,
        InspectError,
    },
};
use serde_json::{Map, Value};
use std::{future::Future, pin::Pin, sync::Arc};

/// Boxed provider operation.
pub type ProviderFuture = Pin<Box<dyn Future<Output = Result<Value, ProviderQueryFailure>> + Send>>;

/// Failure raised by a provider before the registry wraps or classifies it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ProviderQueryFailure {
    /// Failure text surfaced through the inspect registry.
    pub message: String,
    /// Stable inspect code when the provider itself owns one.
    pub code: Option<crate::units::u091::inspect::InspectErrorCode>,
}

impl ProviderQueryFailure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
        }
    }

    pub fn inspect(error: InspectError) -> Self {
        Self {
            message: error.message,
            code: Some(error.code),
        }
    }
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
                    return Err(ProviderQueryFailure::inspect(InspectError::unknown_method(
                        &provider_id,
                        &requested,
                    )));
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
    query: impl FnMut(Option<Value>) -> Result<Value, ProviderQueryFailure> + Send + Sync + 'static,
    input_schema: Value,
    output_schema: Value,
) -> HostCordisInspectProviderRegistration {
    let query = Arc::new(std::sync::Mutex::new(query));
    registration(
        id,
        description,
        method,
        Arc::new(move |input| {
            let result = {
                let mut query = query.lock().expect("provider query mutex poisoned");
                query(input)
            };
            Box::pin(async move { result })
        }),
        input_schema,
        output_schema,
    )
}

/// Cross-lane runtime dependencies consumed by the first-party providers.
pub struct HostInspectProviderDeps {
    /// Live Loader facade; absence reproduces the composed-without-Loader failure.
    pub loader: Option<Arc<dyn LiveLoaderFacade>>,
    /// Native Config schema projector.
    pub projector: Arc<dyn ConfigSchemaProjector>,
    /// Exact running DSH version supplier.
    pub runtime_version: Arc<dyn Fn() -> String + Send + Sync>,
    /// Tool schemas visible to one Agent identity/handle.
    pub tool_schemas: Arc<dyn Fn(&str) -> Value + Send + Sync>,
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
                crate::units::u091::catalog::service_api(),
            )
            .map_err(|error| ProviderQueryFailure::new(error.to_string()))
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
                .map_err(|error| ProviderQueryFailure::new(error.to_string()))
        },
        event_input,
        event_output,
    );

    let loader = deps.loader;
    let projector = deps.projector;
    let config_query = Arc::new(move |input: Option<Value>| -> ProviderFuture {
        let loader = loader.clone();
        let projector = projector.clone();
        Box::pin(async move {
            query_live_config(loader.as_deref(), projector.as_ref(), input.as_ref())
                .await
                .map_err(|error| match error {
                    crate::units::u091::config::LiveConfigError::Inspect(inspect) => {
                        ProviderQueryFailure::inspect(inspect)
                    }
                    other => ProviderQueryFailure::new(other.to_string()),
                })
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
                    return Err(ProviderQueryFailure::inspect(InspectError::unknown_method(
                        "Tool", &requested,
                    )));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u091::config::NativeConfigProjection;
    use async_trait::async_trait;

    struct Projector;

    #[async_trait]
    impl ConfigSchemaProjector for Projector {
        async fn project(
            &self,
            _native: &Value,
            _prefix: &str,
        ) -> Result<NativeConfigProjection, String> {
            unreachable!("no native config in provider construction test")
        }
    }

    fn deps() -> HostInspectProviderDeps {
        HostInspectProviderDeps {
            loader: None,
            projector: Arc::new(Projector),
            runtime_version: Arc::new(|| "1.2.3".to_owned()),
            tool_schemas: Arc::new(|_agent| serde_json::json!([{"name":"demo"}])),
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
        let context = HostInspectQueryContext {
            agent: "a".to_owned(),
            cancelled: false,
        };
        let value = (runtime.query)("getVersion".to_owned(), None, context)
            .await
            .unwrap();
        assert_eq!(value["version"], "1.2.3");
    }

    #[tokio::test]
    async fn unknown_method_is_typed() {
        let providers = host_inspect_providers(deps());
        let context = HostInspectQueryContext {
            agent: "a".to_owned(),
            cancelled: false,
        };
        let error = (providers[0].query)("wrong".to_owned(), None, context)
            .await
            .unwrap_err();
        assert_eq!(error.message, "unknown Service inspect method \"wrong\"");
    }
}
