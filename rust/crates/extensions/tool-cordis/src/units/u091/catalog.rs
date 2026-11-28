//! Exact machine-readable Host Cordis API catalog and progressive query projections.
//!
//! The catalog payload in `data/api-catalog.json` is generated verbatim from the
//! TypeScript oracle's `api-catalog.ts`. Keeping it as data preserves the large
//! source-owned documentation and type declaration corpus byte-for-byte while
//! this module implements the closure and projection behavior natively.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// One named parameter in a Service method or Event listener.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiParameter {
    /// Parameter name from the exact signature.
    pub name: String,
    /// Source-owned parameter contract.
    pub description: String,
}

/// One public service member and its source-owned contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceApiMethod {
    /// Public method signature with its body stripped.
    pub signature: String,
    /// Method purpose and behavior.
    pub description: String,
    /// Named parameters in signature order.
    #[serde(default)]
    pub parameters: Vec<ApiParameter>,
    /// Non-void result contract when documented.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returns: Option<String>,
    /// Documented failure conditions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub throws: Vec<String>,
}

/// One harness `ctx.<key>` service and its public methods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceApiEntry {
    /// The `ctx.<key>` name, e.g. `tools`.
    pub key: String,
    /// First sentence of the service class documentation.
    pub summary: String,
    /// Complete service description.
    pub description: String,
    /// Public methods, bodies stripped, in source order.
    #[serde(default)]
    pub methods: Vec<ServiceApiMethod>,
}

/// One harness event: its dispatch mode, exact signature, and listener contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventApiEntry {
    /// The scoped event name.
    pub name: String,
    /// The dispatch mode from the declaration's `@mode` tag.
    pub mode: String,
    /// The exact listener signature, whitespace-normalized.
    pub signature: String,
    /// First sentence of the event documentation.
    pub summary: String,
    /// Complete event description.
    pub description: String,
    /// Named listener parameters in signature order.
    #[serde(default)]
    pub parameters: Vec<ApiParameter>,
}

/// One inherited `ctx` member group with its summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InheritedApiEntry {
    /// The `ctx` member name(s).
    pub name: String,
    /// One-line summary of what the member does.
    pub summary: String,
}

/// One named type declaration referenced by a Service or Event signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeApiEntry {
    /// The exported type or interface name.
    pub name: String,
    /// The full declaration text, comments stripped.
    pub declaration: String,
}

/// The complete generated catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiCatalog {
    /// Every Host-visible harness service, sorted by key in generated order.
    pub services: Vec<ServiceApiEntry>,
    /// Every generated event entry.
    pub events: Vec<EventApiEntry>,
    /// Every generated named type declaration.
    pub types: Vec<TypeApiEntry>,
    /// Inherited cordis core, loader, HMR, and timer context members.
    pub inherited: Vec<InheritedApiEntry>,
}

static HOST_CATALOG: OnceLock<ApiCatalog> = OnceLock::new();

/// The generated Host catalog. The embedded payload is a build-time constant;
/// deserialization failure would indicate corruption of the checked-in data,
/// so this initialization is deliberately loud.
pub fn host_catalog() -> &'static ApiCatalog {
    HOST_CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("data/api-catalog.json"))
            .expect("embedded Host Cordis API catalog must be valid generated JSON")
    })
}

/// All Host services in generated order.
pub fn service_api() -> &'static [ServiceApiEntry] {
    &host_catalog().services
}

/// All generated events, including internal `cordis/` events. Host provider
/// construction filters those exactly as the TypeScript implementation does.
pub fn event_api() -> &'static [EventApiEntry] {
    &host_catalog().events
}

/// All generated named type declarations.
pub fn type_api() -> &'static [TypeApiEntry] {
    &host_catalog().types
}

/// The inherited `ctx` API in curated order.
pub fn inherited_ctx_api() -> &'static [InheritedApiEntry] {
    &host_catalog().inherited
}

/// Catalog lookup failure preserving the oracle's model-readable message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogQueryError {
    /// No service exists for the exact key.
    #[error("no catalogued Service named \"{0}\"")]
    UnknownService(String),
    /// No event exists for the exact name.
    #[error("no catalogued Event named \"{0}\"")]
    UnknownEvent(String),
}

fn object(fields: impl IntoIterator<Item = (impl Into<String>, Value)>) -> Value {
    let mut map = Map::new();
    for (key, value) in fields {
        map.insert(key.into(), value);
    }
    Value::Object(map)
}

/// JavaScript regular-expression `\w` for the ASCII identifiers appearing in
/// the generated declaration corpus.
fn is_regex_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Equivalent to `new RegExp(`\\b${name}\\b`).test(text)` for ASCII identifier
/// names, without compiling one regex per catalog entry.
fn contains_word(text: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    for (start, _) in text.match_indices(needle) {
        let end = start + needle.len();
        let before = start > 0 && is_regex_word(text.as_bytes()[start - 1]);
        let after = end < text.len() && is_regex_word(text.as_bytes()[end]);
        if !before && !after {
            return true;
        }
    }
    false
}

/// Compute the generated type-closure algorithm exactly: repeatedly scan the
/// complete type corpus in generated order, add declarations referenced by the
/// current frontier, then continue from the newly added declarations.
pub fn referenced_type_closure_with(types: &[TypeApiEntry], seeds: &[String]) -> Vec<TypeApiEntry> {
    let mut included = std::collections::HashSet::new();
    let mut frontier: Vec<String> = seeds.to_vec();
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for entry in types {
            if included.contains(&entry.name) {
                continue;
            }
            if !frontier.iter().any(|text| contains_word(text, &entry.name)) {
                continue;
            }
            included.insert(entry.name.clone());
            next.push(entry.declaration.clone());
        }
        frontier = next;
    }
    types
        .iter()
        .filter(|entry| included.contains(&entry.name))
        .cloned()
        .collect()
}

/// Compute the type closure for the embedded Host catalog.
pub fn referenced_type_closure(seeds: &[String]) -> Vec<TypeApiEntry> {
    referenced_type_closure_with(type_api(), seeds)
}

fn is_identifier(key: &str) -> bool {
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_' || first == b'$')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$')
}

fn context_property(key: &str) -> String {
    if is_identifier(key) {
        format!("ctx.{key}")
    } else {
        format!(
            "ctx[{}]",
            serde_json::to_string(key).expect("string serialization cannot fail")
        )
    }
}

/// Project the Service Catalog as a compact directory or one exact coding contract.
pub fn query_service_api(
    key: Option<&str>,
    services: &[ServiceApiEntry],
) -> Result<Value, CatalogQueryError> {
    query_service_api_with_types(key, services, type_api())
}

/// Catalog projection parameterized by the type corpus so the client runner can
/// use the identical algorithm with its own generated data.
pub fn query_service_api_with_types(
    key: Option<&str>,
    services: &[ServiceApiEntry],
    types: &[TypeApiEntry],
) -> Result<Value, CatalogQueryError> {
    if key.is_none() {
        let entries = services
            .iter()
            .map(|service| {
                object([
                    ("key", Value::String(service.key.clone())),
                    ("description", Value::String(service.summary.clone())),
                    (
                        "methods",
                        Value::Array(
                            service
                                .methods
                                .iter()
                                .map(|method| {
                                    object([("signature", Value::String(method.signature.clone()))])
                                })
                                .collect(),
                        ),
                    ),
                ])
            })
            .collect();
        return Ok(object([
            ("mode", Value::String("catalog".to_owned())),
            ("services", Value::Array(entries)),
        ]));
    }

    let key = key.expect("checked above");
    let service = services
        .iter()
        .find(|candidate| candidate.key == key)
        .ok_or_else(|| CatalogQueryError::UnknownService(key.to_owned()))?;
    let methods = serde_json::to_value(&service.methods).expect("catalog methods serialize");
    let seeds: Vec<String> = service
        .methods
        .iter()
        .map(|method| method.signature.clone())
        .collect();
    let referenced = serde_json::to_value(referenced_type_closure_with(types, &seeds))
        .expect("catalog types serialize");
    Ok(object([
        ("mode", Value::String("service".to_owned())),
        (
            "service",
            object([
                ("key", Value::String(service.key.clone())),
                ("description", Value::String(service.description.clone())),
                (
                    "access",
                    object([
                        (
                            "optional",
                            object([
                                (
                                    "expression",
                                    Value::String(format!(
                                        "ctx.get({})",
                                        serde_json::to_string(&service.key)
                                            .expect("string serialization cannot fail")
                                    )),
                                ),
                                ("requiresUndefinedCheck", Value::Bool(true)),
                            ]),
                        ),
                        (
                            "hardDependency",
                            object([
                                (
                                    "inject",
                                    Value::Array(vec![Value::String(service.key.clone())]),
                                ),
                                ("expression", Value::String(context_property(&service.key))),
                            ]),
                        ),
                    ]),
                ),
                ("methods", methods),
            ]),
        ),
        ("referencedTypes", referenced),
    ]))
}

/// Project the Event Catalog as a compact directory or one exact listener contract.
pub fn query_event_api(
    name: Option<&str>,
    events: &[EventApiEntry],
) -> Result<Value, CatalogQueryError> {
    query_event_api_with_types(name, events, type_api())
}

/// Event projection parameterized by the type corpus for cross-platform reuse.
pub fn query_event_api_with_types(
    name: Option<&str>,
    events: &[EventApiEntry],
    types: &[TypeApiEntry],
) -> Result<Value, CatalogQueryError> {
    if name.is_none() {
        let entries = events
            .iter()
            .map(|event| {
                object([
                    ("name", Value::String(event.name.clone())),
                    ("description", Value::String(event.summary.clone())),
                    ("mode", Value::String(event.mode.clone())),
                    ("signature", Value::String(event.signature.clone())),
                ])
            })
            .collect();
        return Ok(object([
            ("mode", Value::String("catalog".to_owned())),
            ("events", Value::Array(entries)),
        ]));
    }

    let name = name.expect("checked above");
    let event = events
        .iter()
        .find(|candidate| candidate.name == name)
        .ok_or_else(|| CatalogQueryError::UnknownEvent(name.to_owned()))?;
    let referenced = serde_json::to_value(referenced_type_closure_with(
        types,
        &[event.signature.clone()],
    ))
    .expect("catalog types serialize");
    Ok(object([
        ("mode", Value::String("event".to_owned())),
        (
            "event",
            object([
                ("name", Value::String(event.name.clone())),
                ("description", Value::String(event.description.clone())),
                ("mode", Value::String(event.mode.clone())),
                ("signature", Value::String(event.signature.clone())),
                (
                    "parameters",
                    serde_json::to_value(&event.parameters).expect("event parameters serialize"),
                ),
            ]),
        ),
        ("referencedTypes", referenced),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_host_catalog_has_generated_shape() {
        assert_eq!(service_api().len(), 120);
        assert_eq!(event_api().len(), 100);
        assert_eq!(type_api().len(), 1408);
        assert_eq!(inherited_ctx_api().len(), 9);
    }

    #[test]
    fn service_directory_is_compact() {
        let value = query_service_api(None, service_api()).unwrap();
        assert_eq!(value["mode"], "catalog");
        let first = &value["services"][0];
        assert!(first.get("key").is_some());
        assert!(first["methods"][0].get("signature").is_some());
        assert!(first["methods"][0].get("description").is_none());
    }

    #[test]
    fn exact_service_includes_access_and_type_closure() {
        let value = query_service_api(Some("tools"), service_api()).unwrap();
        assert_eq!(value["mode"], "service");
        assert_eq!(
            value["service"]["access"]["optional"]["requiresUndefinedCheck"],
            true
        );
        assert!(value["referencedTypes"].as_array().unwrap().len() > 0);
    }

    #[test]
    fn projections_preserve_oracle_key_order() {
        // `preserve_order` serialization must emit the oracle's object literal
        // key order byte-for-byte: it is the wire shape the model consumes.
        let value = query_service_api(Some("tools"), service_api()).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["mode", "service", "referencedTypes"]);
        let service_keys: Vec<&str> = value["service"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(service_keys, ["key", "description", "access", "methods"]);
        let access_keys: Vec<&str> = value["service"]["access"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(access_keys, ["optional", "hardDependency"]);
        let method_keys: Vec<&str> = value["service"]["methods"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(method_keys.first(), Some(&"signature"));
        let event = query_event_api(Some("agent/status"), event_api()).unwrap();
        let event_keys: Vec<&str> = event
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(event_keys, ["mode", "event", "referencedTypes"]);
        let inner_keys: Vec<&str> = event["event"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            inner_keys,
            ["name", "description", "mode", "signature", "parameters"]
        );
    }

    #[test]
    fn type_matching_uses_word_boundaries() {
        assert!(contains_word("x: ShellRunResult", "ShellRunResult"));
        assert!(!contains_word("ShellRunResultExtra", "ShellRunResult"));
        assert!(!contains_word("MyShellRunResult", "ShellRunResult"));
    }
}
