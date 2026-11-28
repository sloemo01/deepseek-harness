//! Built-in Client inspect providers over live Client-owned services.

use crate::units::u092::catalog::{ClientSlotEntry, slot_entry};
use crate::units::u096b::api_catalog::{query_event_api, query_service_api};
use crate::units::u096c::inspect_registry::ClientCordisInspectProviderRegistration;
use crate::units::u096c::wire::{CordisInspectMethodManifest, CordisInspectProviderManifest};
use serde_json::{Map, Value};
use std::{future::Future, pin::Pin, sync::Arc};

/// Boxed provider result.
pub type ClientProviderFuture = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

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
                    ("description", Value::String((*description).to_owned())),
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
    query: impl Fn(Option<Value>) -> Result<Value, String> + Send + Sync + 'static,
    input_schema: Value,
    output_schema: Value,
) -> ClientCordisInspectProviderRegistration {
    let query = Arc::new(query);
    let expected = method.to_owned();
    let provider_id = id.to_owned();
    ClientCordisInspectProviderRegistration {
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
            let result = if requested == expected {
                query(input)
            } else {
                Err(format!(
                    "unknown {} inspect method \"{}\"",
                    provider_id, requested
                ))
            };
            Box::pin(async move { result })
        }),
    }
}

/// Exact Client closure symbols exposed by the evaluator and guard.
pub fn client_builtin_inspection() -> Value {
    serde_json::json!([
        {
            "name": "ctx",
            "description": "Restricted Cordis Context. Prefer ctx.get(name) with an undefined check; use inject only for hard dependencies.",
            "signatures": [
                "ctx.get(name: string): unknown | undefined",
                "ctx.on(name: string, listener: Function): () => void",
                "ctx.provide(name: string, value: unknown): () => void",
                "ctx.effect(callback: Function, label?: string): () => void"
            ]
        },
        {
            "name": "React",
            "description": "React runtime exposed without JSX transformation.",
            "signatures": [
                "React.createElement(type, props, ...children): ReactElement",
                "React.useState(initial)",
                "React.useEffect(effect, deps)"
            ]
        },
        {
            "name": "host",
            "description": "Package-private JSON RPC from Client to this Package's Host half.",
            "signatures": ["host.call(method: string, args?: JsonValue): Promise<JsonValue>"]
        },
        {
            "name": "styles",
            "description": "Package-owned stylesheet insertion cleaned up with the Client run.",
            "signatures": ["styles.insert(css: string): () => void"]
        },
        {
            "name": "console",
            "description": "Package-tagged browser logging.",
            "signatures": ["console.log(...values): void", "console.error(...values): void"]
        }
    ])
}

/// Live composition node projected by the Slot registry.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveCompositionNode {
    Factory {
        name: String,
        scope: String,
        registrant: Option<String>,
        children: Vec<LiveCompositionNode>,
    },
    Slot {
        name: String,
        kind: String,
        scope: String,
        declared_by: Option<String>,
        occupants: Vec<Value>,
        children: Vec<LiveCompositionNode>,
    },
}

impl LiveCompositionNode {
    pub fn name(&self) -> &str {
        match self {
            Self::Factory { name, .. } | Self::Slot { name, .. } => name,
        }
    }

    pub fn children(&self) -> &[LiveCompositionNode] {
        match self {
            Self::Factory { children, .. } | Self::Slot { children, .. } => children,
        }
    }
}

/// Live Slot inspection facade.
pub trait ClientSlotsInspectionFacade: Send + Sync {
    /// Return topology trees, optionally selected by exact root name.
    fn snapshot(&self, root: Option<&str>) -> Result<Vec<LiveCompositionNode>, String>;
}

/// Theme inspection facade.
pub trait ClientThemeInspectionFacade: Send + Sync {
    /// Export current token names and light/dark override requirements.
    fn export_inspect_tokens(&self) -> Result<Value, String>;
}

/// Dependencies captured at provider construction. Facades perform lookup at
/// query time, preserving the TypeScript behavior of reading live services then.
pub struct ClientInspectProviderDeps {
    pub slots: Arc<dyn ClientSlotsInspectionFacade>,
    pub theme: Arc<dyn ClientThemeInspectionFacade>,
}

/// Construct the first-party Client provider registrations.
pub fn client_inspect_providers(
    deps: ClientInspectProviderDeps,
) -> Vec<ClientCordisInspectProviderRegistration> {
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
    let subtree_input = serde_json::json!({
        "type": "object",
        "properties": {
            "root": {
                "type": "string",
                "description": "Exact live Slot key or factory:<name>. When supplied, selected contains that declaration."
            }
        },
        "additionalProperties": false
    });
    let subtree_output = serde_json::json!({
        "description": "Compact topology trees. An exact Slot includes its catalog and occupants; an exact Factory includes identity, scope, and registrant."
    });

    let service = registration(
        "Service",
        "Progressive Client Service discovery: compact capability/signature directory, then one exact coding contract.",
        "listService",
        |input| {
            query_service_api(read_exact(input.as_ref(), "service").as_deref())
                .map_err(|error| error.to_string())
        },
        service_input,
        service_output,
    );
    let event = registration(
        "Event",
        "Progressive Client Event discovery: compact listener directory, then one exact event contract.",
        "listEvents",
        |input| {
            query_event_api(read_exact(input.as_ref(), "event").as_deref())
                .map_err(|error| error.to_string())
        },
        event_input,
        event_output,
    );
    let builtin = registration(
        "Builtin",
        "Plain-JavaScript symbols available to a dynamic Client half.",
        "listBuiltins",
        |_input| {
            Ok(object([
                ("builtins", client_builtin_inspection()),
                ("referencedTypes", Value::Array(vec![])),
            ]))
        },
        empty_input(),
        any_output(),
    );

    let slots_facade = deps.slots;
    let slots_query = Arc::new(
        move |requested: String, input: Option<Value>, _context| -> ClientProviderFuture {
            let slots_facade = slots_facade.clone();
            Box::pin(async move {
                if requested != "listSubTree" {
                    return Err(format!("unknown Slots inspect method \"{requested}\""));
                }
                let root = input
                    .as_ref()
                    .and_then(Value::as_object)
                    .and_then(|object| object.get("root"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let trees = slots_facade.snapshot(root.as_deref())?;
                let selected = trees.first();
                let mut result = Map::new();
                if let Some(root) = &root {
                    result.insert(
                        "requestedRoot".to_owned(),
                        object([
                            ("name", Value::String(root.clone())),
                            ("available", Value::Bool(!trees.is_empty())),
                        ]),
                    );
                }
                result.insert(
                    "trees".to_owned(),
                    Value::Array(trees.iter().map(compact_slot_tree).collect()),
                );
                if root.is_some() {
                    if let Some(selected) = selected {
                        result.insert("selected".to_owned(), inspect_live_slot(selected));
                    }
                }
                result.insert("referencedTypes".to_owned(), Value::Array(vec![]));
                Ok(Value::Object(result))
            })
        },
    );
    let slots = ClientCordisInspectProviderRegistration {
        manifest: CordisInspectProviderManifest {
            id: "Slots".to_owned(),
            description: "Progressive live Slot inspection with explicit Slot and Factory topology nodes.".to_owned(),
            methods: vec![CordisInspectMethodManifest {
                name: "listSubTree".to_owned(),
                description: "Return compact live Slot and Factory trees, plus available detail for one exact root.".to_owned(),
                input_schema: subtree_input,
                output_schema: subtree_output,
            }],
        },
        query: slots_query,
    };

    let theme_facade = deps.theme;
    let theme = registration(
        "Theme",
        "Current theme token names and light/dark override requirements.",
        "listTokens",
        move |_input| {
            theme_facade.export_inspect_tokens().map(|tokens| {
                object([
                    ("tokens", tokens),
                    ("referencedTypes", Value::Array(vec![])),
                ])
            })
        },
        empty_input(),
        any_output(),
    );

    vec![service, event, builtin, slots, theme]
}

fn compact_slot_tree(node: &LiveCompositionNode) -> Value {
    match node {
        LiveCompositionNode::Factory {
            name,
            scope,
            children,
            ..
        } => object([
            ("type", Value::String("factory".to_owned())),
            ("name", Value::String(name.clone())),
            ("scope", Value::String(scope.clone())),
            (
                "children",
                Value::Array(children.iter().map(compact_slot_tree).collect()),
            ),
        ]),
        LiveCompositionNode::Slot {
            name,
            kind,
            scope,
            children,
            ..
        } => {
            let mut result = Map::new();
            result.insert("type".to_owned(), Value::String("slot".to_owned()));
            result.insert("name".to_owned(), Value::String(name.clone()));
            result.insert("kind".to_owned(), Value::String(kind.clone()));
            result.insert("scope".to_owned(), Value::String(scope.clone()));
            if let Some(catalog) = slot_entry(name) {
                result.insert("purpose".to_owned(), Value::String(catalog.summary.clone()));
                result.insert(
                    "replaceRisk".to_owned(),
                    Value::String(catalog.replace_risk.clone()),
                );
                if !catalog.register_options.is_empty() {
                    result.insert(
                        "registration".to_owned(),
                        Value::Array(
                            catalog
                                .register_options
                                .iter()
                                .map(|option| {
                                    object([
                                        ("name", Value::String(option.name.clone())),
                                        ("type", Value::String(option.type_.clone())),
                                        ("required", Value::Bool(option.requirement == "required")),
                                    ])
                                })
                                .collect(),
                        ),
                    );
                }
                if !catalog.key_domain.is_empty() {
                    let guarded = guarded_slot_keys(&catalog.key);
                    result.insert(
                        "keyDomain".to_owned(),
                        Value::String(
                            guarded
                                .as_ref()
                                .map(|(_, description)| (*description).to_owned())
                                .unwrap_or_else(|| catalog.key_domain.clone()),
                        ),
                    );
                    if let Some((values, _)) = guarded {
                        result.insert(
                            "allowedKeys".to_owned(),
                            Value::Array(
                                values
                                    .iter()
                                    .map(|(value, description)| {
                                        object([
                                            ("value", Value::String((*value).to_owned())),
                                            (
                                                "description",
                                                Value::String((*description).to_owned()),
                                            ),
                                        ])
                                    })
                                    .collect(),
                            ),
                        );
                    }
                }
            }
            result.insert(
                "children".to_owned(),
                Value::Array(children.iter().map(compact_slot_tree).collect()),
            );
            Value::Object(result)
        }
    }
}

fn inspect_live_slot(node: &LiveCompositionNode) -> Value {
    match node {
        LiveCompositionNode::Factory {
            name,
            scope,
            registrant,
            ..
        } => {
            let mut result = Map::new();
            result.insert("type".to_owned(), Value::String("factory".to_owned()));
            result.insert("name".to_owned(), Value::String(name.clone()));
            result.insert("scope".to_owned(), Value::String(scope.clone()));
            if let Some(registrant) = registrant {
                result.insert("registrant".to_owned(), Value::String(registrant.clone()));
            }
            Value::Object(result)
        }
        LiveCompositionNode::Slot {
            name,
            kind,
            scope,
            declared_by,
            occupants,
            ..
        } => {
            let mut result = Map::new();
            result.insert("type".to_owned(), Value::String("slot".to_owned()));
            result.insert("name".to_owned(), Value::String(name.clone()));
            result.insert("kind".to_owned(), Value::String(kind.clone()));
            result.insert("scope".to_owned(), Value::String(scope.clone()));
            if let Some(declared_by) = declared_by {
                result.insert("declaredBy".to_owned(), Value::String(declared_by.clone()));
            }
            result.insert("occupants".to_owned(), Value::Array(occupants.clone()));
            if let Some(catalog) = slot_entry(name) {
                result.insert("catalog".to_owned(), inspect_slot_catalog(catalog));
            }
            Value::Object(result)
        }
    }
}

fn guarded_slot_keys(key: &str) -> Option<(Vec<(&'static str, &'static str)>, &'static str)> {
    if key != "tool.view.cordis" {
        return None;
    }
    Some((
        vec![(
            "self",
            "The only accepted key. The Guard binds it to this Package's pluginId and packageId.",
        )],
        "fixed by the dynamic Client Guard",
    ))
}

fn inspect_slot_catalog(entry: &ClientSlotEntry) -> Value {
    let guarded = guarded_slot_keys(&entry.key);
    let mut result = Map::new();
    result.insert("description".to_owned(), Value::String(entry.doc.clone()));
    result.insert(
        "registration".to_owned(),
        Value::Array(
            entry
                .register_options
                .iter()
                .map(|option| {
                    object([
                        ("name", Value::String(option.name.clone())),
                        ("type", Value::String(option.type_.clone())),
                        ("required", Value::Bool(option.requirement == "required")),
                        ("description", Value::String(option.doc.clone())),
                    ])
                })
                .collect(),
        ),
    );
    result.insert(
        "ownerProps".to_owned(),
        Value::Array(
            entry
                .owner_props
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    result.insert(
        "ownerPropsReferences".to_owned(),
        Value::Array(
            entry
                .owner_props_references
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    result.insert(
        "standardProps".to_owned(),
        Value::Array(
            entry
                .standard_props
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    result.insert(
        "keyDomain".to_owned(),
        Value::String(
            guarded
                .as_ref()
                .map(|(_, description)| (*description).to_owned())
                .unwrap_or_else(|| entry.key_domain.clone()),
        ),
    );
    if let Some((values, _)) = guarded {
        result.insert(
            "allowedKeys".to_owned(),
            Value::Array(
                values
                    .iter()
                    .map(|(value, description)| {
                        object([
                            ("value", Value::String((*value).to_owned())),
                            ("description", Value::String((*description).to_owned())),
                        ])
                    })
                    .collect(),
            ),
        );
    }
    result.insert(
        "hookContext".to_owned(),
        Value::String(entry.hook_context.clone()),
    );
    result.insert(
        "slotInject".to_owned(),
        Value::String(entry.slot_inject.clone()),
    );
    result.insert(
        "replaceRisk".to_owned(),
        Value::String(entry.replace_risk.clone()),
    );
    Value::Object(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u096c::inspect_registry::ClientCordisInspectQueryContext;
    use crate::units::u096c::wire::SessionId;

    struct Slots;
    struct Theme;

    impl ClientSlotsInspectionFacade for Slots {
        fn snapshot(&self, _root: Option<&str>) -> Result<Vec<LiveCompositionNode>, String> {
            Ok(vec![LiveCompositionNode::Factory {
                name: "provider.factory".to_owned(),
                scope: "root".to_owned(),
                registrant: Some("root".to_owned()),
                children: vec![LiveCompositionNode::Slot {
                    name: "provider.factory.child".to_owned(),
                    kind: "single".to_owned(),
                    scope: "root".to_owned(),
                    declared_by: None,
                    occupants: vec![],
                    children: vec![],
                }],
            }])
        }
    }

    impl ClientThemeInspectionFacade for Theme {
        fn export_inspect_tokens(&self) -> Result<Value, String> {
            Ok(serde_json::json!([]))
        }
    }

    fn context() -> ClientCordisInspectQueryContext {
        ClientCordisInspectQueryContext {
            signal: crate::units::u096c::inspect_registry::InspectCancellation::new(),
            session_id: SessionId::new("s"),
        }
    }

    #[tokio::test]
    async fn providers_have_exact_order_and_builtin_payload() {
        let providers = client_inspect_providers(ClientInspectProviderDeps {
            slots: Arc::new(Slots),
            theme: Arc::new(Theme),
        });
        assert_eq!(
            providers
                .iter()
                .map(|provider| provider.manifest.id.as_str())
                .collect::<Vec<_>>(),
            ["Service", "Event", "Builtin", "Slots", "Theme"]
        );
        let result = (providers[2].query)("listBuiltins".to_owned(), None, context())
            .await
            .unwrap();
        assert_eq!(result["builtins"][0]["name"], "ctx");
    }

    #[tokio::test]
    async fn slot_topology_is_strictly_discriminated() {
        let providers = client_inspect_providers(ClientInspectProviderDeps {
            slots: Arc::new(Slots),
            theme: Arc::new(Theme),
        });
        let result = (providers[3].query)("listSubTree".to_owned(), None, context())
            .await
            .unwrap();
        assert_eq!(result["trees"][0]["type"], "factory");
        assert_eq!(result["trees"][0]["children"][0]["type"], "slot");
    }
}
