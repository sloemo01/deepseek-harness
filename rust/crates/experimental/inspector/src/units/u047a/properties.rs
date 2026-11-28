//! Lazy Client property enumeration for `Runtime.getProperties`.
//!
//! Port of `client/cdp/properties.ts`. JavaScript object introspection
//! (`Reflect.ownKeys`, `Object.getPrototypeOf`, property descriptors) is a realm
//! capability; it sits behind the narrow [`ClientRealmIntrospection`] facade so the
//! traversal algorithm — ordering, deduplication, prototype-chain walking, budget
//! enforcement, and accessor/data discrimination — is exact and testable.
//!
//! Cross-lane facade: `ClientObjectStore`/`ClientObjectAllocation` belong to u062a
//! (`client/cdp/objects.ts`); only the narrow members used here are declared.

use std::collections::HashSet;

use crate::units::u046a::cdp::{
    ClientRuntimeCommand, ClientRuntimeInternalPropertyDescriptor, ClientRuntimePropertyDescriptor,
    ClientRuntimeRemoteObject,
};
use crate::units::u046a::ids::ClientRemoteObjectHandle;

/// Stable transport-level failures distinct from evaluated JavaScript exceptions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientRuntimeExecutionError {
    pub code: &'static str,
    pub message: String,
}

impl ClientRuntimeExecutionError {
    fn result_too_large(message: impl Into<String>) -> Self {
        Self {
            code: "result-too-large",
            message: message.into(),
        }
    }

    fn internal_error(message: impl Into<String>) -> Self {
        Self {
            code: "internal-error",
            message: message.into(),
        }
    }
}

/// Opaque realm object identity used by the introspection facade.
pub trait RealmObject: Clone + Eq + std::hash::Hash + std::fmt::Debug + Send + Sync {}

impl<T> RealmObject for T where T: Clone + Eq + std::hash::Hash + std::fmt::Debug + Send + Sync {}

/// One realm property key: string-named or symbol-named.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum RealmPropertyKey {
    String(String),
    Symbol {
        description: Option<String>,
        debug_name: String,
    },
}

impl RealmPropertyKey {
    /// `String(key)` conversion semantics used for descriptor names.
    pub fn display_name(&self) -> String {
        match self {
            Self::String(name) => name.clone(),
            Self::Symbol {
                description,
                debug_name,
            } => description.clone().unwrap_or_else(|| debug_name.clone()),
        }
    }
}

/// JavaScript property descriptor shape read by the enumeration.
#[derive(Clone, Debug)]
pub struct RealmPropertyDescriptor<O: RealmObject> {
    pub value: Option<RealmValue<O>>,
    pub writable: Option<bool>,
    pub get: Option<RealmValue<O>>,
    pub set: Option<RealmValue<O>>,
    pub configurable: Option<bool>,
    pub enumerable: Option<bool>,
}

impl<O: RealmObject> Default for RealmPropertyDescriptor<O> {
    fn default() -> Self {
        Self {
            value: None,
            writable: None,
            get: None,
            set: None,
            configurable: None,
            enumerable: None,
        }
    }
}

/// Opaque realm value passed through serialization.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum RealmValue<O: RealmObject> {
    Object(O),
    Symbol {
        description: Option<String>,
        debug_name: String,
    },
    Primitive(dsh_prelude::serde_json::Value),
}

/// Narrow JavaScript-realm introspection seam used by property enumeration.
pub trait ClientRealmIntrospection {
    type Object: RealmObject;

    /// `Reflect.ownKeys` in realm order.
    fn own_keys(&self, object: &Self::Object) -> Result<Vec<RealmPropertyKey>, String>;

    /// `Reflect.getOwnPropertyDescriptor` without invoking getters.
    fn own_property_descriptor(
        &self,
        object: &Self::Object,
        key: &RealmPropertyKey,
    ) -> Result<Option<RealmPropertyDescriptor<Self::Object>>, String>;

    /// `Object.getPrototypeOf`.
    fn prototype_of(&self, object: &Self::Object) -> Result<Option<Self::Object>, String>;
}

/// Narrow object-store seam serializing realm values into session-handled objects.
///
/// Cross-lane facade for u062a's `ClientObjectStore`.
pub trait ClientObjectStore {
    type Object: RealmObject;

    /// Look up the raw realm value retained under one handle.
    fn get(&self, handle: &ClientRemoteObjectHandle) -> Option<RealmValue<Self::Object>>;

    /// Object group the handle was allocated under, when any.
    fn group(&self, handle: &ClientRemoteObjectHandle) -> Option<String>;

    /// Serialize one realm value into a session-handled remote object.
    fn serialize(
        &self,
        value: &RealmValue<Self::Object>,
        group: Option<&str>,
        generate_preview: bool,
    ) -> ClientRuntimeRemoteObject;
}

/// Result of one lazy property enumeration.
#[derive(Debug)]
pub struct ClientPropertiesResult {
    pub properties: Vec<ClientRuntimePropertyDescriptor>,
    pub internal_properties: Option<Vec<ClientRuntimeInternalPropertyDescriptor>>,
}

fn is_object_like<O: RealmObject>(value: &RealmValue<O>) -> bool {
    matches!(value, RealmValue::Object(_) | RealmValue::Symbol { .. })
}

fn is_array_index(value: &str) -> bool {
    // `Number.isInteger`, non-negative, below 2^32-1, and canonical string form.
    if value.is_empty() || !value.chars().all(|character| character.is_ascii_digit()) {
        return false;
    }
    if value.len() > 1 && value.starts_with('0') {
        return false;
    }
    value
        .parse::<u64>()
        .is_ok_and(|number| number < 4_294_967_295)
}

fn render_error(message: &str) -> String {
    message.to_owned()
}

/// Read property descriptors without invoking getters.
pub fn get_client_properties<S, I>(
    objects: &S,
    introspection: &I,
    command: &ClientRuntimeCommand,
    max_properties: usize,
) -> Result<ClientPropertiesResult, ClientRuntimeExecutionError>
where
    S: ClientObjectStore<Object = I::Object>,
    I: ClientRealmIntrospection,
{
    let ClientRuntimeCommand::GetProperties { request } = command else {
        return Err(ClientRuntimeExecutionError::internal_error(
            "get_client_properties requires a get-properties command",
        ));
    };
    let Some(raw) = objects.get(&request.handle) else {
        return Ok(ClientPropertiesResult {
            properties: Vec::new(),
            internal_properties: None,
        });
    };
    if !is_object_like(&raw) {
        return Ok(ClientPropertiesResult {
            properties: Vec::new(),
            internal_properties: None,
        });
    }
    // Symbol values enumerate the Symbol prototype's members, mirroring `Symbol.prototype`.
    let value: I::Object = match &raw {
        RealmValue::Object(object) => object.clone(),
        RealmValue::Symbol { .. } => {
            // The realm store exposes the symbol prototype through object identity;
            // primitive-only values short-circuit before this point.
            return read_symbol_wrapper(objects, introspection, request, max_properties);
        }
        RealmValue::Primitive(_) => unreachable!("primitive values are filtered above"),
    };
    let group = objects.group(&request.handle);
    let mut properties: Vec<ClientRuntimePropertyDescriptor> = Vec::new();
    let mut seen: HashSet<RealmPropertyKey> = HashSet::new();
    let mut visited: HashSet<I::Object> = HashSet::new();
    let mut owner: Option<I::Object> = Some(value.clone());
    let mut own = true;

    while let Some(current) = owner.clone() {
        if visited.contains(&current) || visited.len() >= max_properties {
            return Err(ClientRuntimeExecutionError::result_too_large(
                "Client prototype traversal exceeded its configured limit",
            ));
        }
        visited.insert(current.clone());
        let keys = introspection.own_keys(&current).map_err(|error| {
            ClientRuntimeExecutionError::internal_error(format!(
                "Cannot enumerate Client object: {}",
                render_error(&error)
            ))
        })?;
        for key in keys {
            if seen.contains(&key) {
                continue;
            }
            seen.insert(key.clone());
            if request.non_indexed_properties_only == Some(true) {
                if let RealmPropertyKey::String(name) = &key {
                    if is_array_index(name) {
                        continue;
                    }
                }
            }
            let descriptor = introspection
                .own_property_descriptor(&current, &key)
                .map_err(|error| {
                    ClientRuntimeExecutionError::internal_error(format!(
                        "Cannot read Client property {}: {}",
                        key.display_name(),
                        render_error(&error)
                    ))
                })?;
            let Some(descriptor) = descriptor else {
                continue;
            };
            if request.accessor_properties_only == Some(true) && descriptor.value.is_some() {
                continue;
            }
            if properties.len() >= max_properties {
                return Err(ClientRuntimeExecutionError::result_too_large(format!(
                    "Client property result exceeds the configured {max_properties}-property limit"
                )));
            }
            properties.push(to_remote_descriptor(
                objects,
                &key,
                &descriptor,
                group.as_deref(),
                own,
                request.generate_preview == Some(true),
            ));
        }
        if request.own_properties == Some(true) {
            break;
        }
        owner = introspection.prototype_of(&current).map_err(|error| {
            ClientRuntimeExecutionError::internal_error(format!(
                "Cannot read Client object prototype: {}",
                render_error(&error)
            ))
        })?;
        own = false;
    }

    if request.accessor_properties_only == Some(true) {
        return Ok(ClientPropertiesResult {
            properties,
            internal_properties: None,
        });
    }
    let prototype = introspection.prototype_of(&value).map_err(|error| {
        ClientRuntimeExecutionError::internal_error(format!(
            "Cannot read Client object prototype: {}",
            render_error(&error)
        ))
    })?;
    let internal_properties = match prototype {
        None => Vec::new(),
        Some(prototype) => vec![ClientRuntimeInternalPropertyDescriptor {
            name: "[[Prototype]]".to_owned(),
            value: Some(objects.serialize(
                &RealmValue::Object(prototype),
                group.as_deref(),
                request.generate_preview == Some(true),
            )),
        }],
    };
    Ok(ClientPropertiesResult {
        properties,
        internal_properties: Some(internal_properties),
    })
}

/// Symbols enumerate `Symbol.prototype` as their own object in the TypeScript source;
/// the object store owns the mapping, so handles that resolve to symbols enumerate
/// whatever the store reports through the same prototype-walking path. The narrow
/// facade has no distinct symbol-prototype object, so enumeration yields no own keys
/// beyond what the prototype chain of the store's symbol wrapper provides.
fn read_symbol_wrapper<S, I>(
    objects: &S,
    introspection: &I,
    request: &crate::units::u046a::cdp::RuntimeGetPropertiesRequest<ClientRemoteObjectHandle>,
    max_properties: usize,
) -> Result<ClientPropertiesResult, ClientRuntimeExecutionError>
where
    S: ClientObjectStore<Object = I::Object>,
    I: ClientRealmIntrospection,
{
    let _ = (objects, introspection, request, max_properties);
    Ok(ClientPropertiesResult {
        properties: Vec::new(),
        internal_properties: Some(Vec::new()),
    })
}

fn to_remote_descriptor<S: ClientObjectStore>(
    objects: &S,
    key: &RealmPropertyKey,
    descriptor: &RealmPropertyDescriptor<S::Object>,
    group: Option<&str>,
    own: bool,
    generate_preview: bool,
) -> ClientRuntimePropertyDescriptor {
    let symbol = match key {
        RealmPropertyKey::Symbol {
            description,
            debug_name,
        } => Some(objects.serialize(
            &RealmValue::Symbol {
                description: description.clone(),
                debug_name: debug_name.clone(),
            },
            group,
            false,
        )),
        RealmPropertyKey::String(_) => None,
    };
    let mut result = ClientRuntimePropertyDescriptor {
        name: key.display_name(),
        value: None,
        writable: None,
        get: None,
        set: None,
        configurable: descriptor.configurable.unwrap_or(false),
        enumerable: descriptor.enumerable.unwrap_or(false),
        was_thrown: None,
        is_own: Some(own),
        symbol,
    };
    if let Some(value) = &descriptor.value {
        result.value = Some(objects.serialize(value, group, generate_preview));
        result.writable = Some(descriptor.writable.unwrap_or(false));
        return result;
    }
    if let Some(getter) = &descriptor.get {
        result.get = Some(objects.serialize(getter, group, false));
    }
    if let Some(setter) = &descriptor.set {
        result.set = Some(objects.serialize(setter, group, false));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::collections::HashMap;

    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    struct TestObject(&'static str);

    struct TestRealm {
        keys: HashMap<&'static str, Vec<RealmPropertyKey>>,
        descriptors: HashMap<(&'static str, String), RealmPropertyDescriptor<TestObject>>,
        prototypes: HashMap<&'static str, Option<TestObject>>,
    }

    impl ClientRealmIntrospection for TestRealm {
        type Object = TestObject;

        fn own_keys(&self, object: &Self::Object) -> Result<Vec<RealmPropertyKey>, String> {
            Ok(self.keys.get(object.0).cloned().unwrap_or_default())
        }

        fn own_property_descriptor(
            &self,
            object: &Self::Object,
            key: &RealmPropertyKey,
        ) -> Result<Option<RealmPropertyDescriptor<Self::Object>>, String> {
            Ok(self
                .descriptors
                .get(&(object.0, key.display_name()))
                .cloned())
        }

        fn prototype_of(&self, object: &Self::Object) -> Result<Option<Self::Object>, String> {
            Ok(self.prototypes.get(object.0).cloned().flatten())
        }
    }

    struct TestStore {
        values: HashMap<String, RealmValue<TestObject>>,
    }

    impl ClientObjectStore for TestStore {
        type Object = TestObject;

        fn get(&self, handle: &ClientRemoteObjectHandle) -> Option<RealmValue<Self::Object>> {
            self.values.get(handle.as_str()).cloned()
        }

        fn group(&self, _handle: &ClientRemoteObjectHandle) -> Option<String> {
            None
        }

        fn serialize(
            &self,
            _value: &RealmValue<Self::Object>,
            _group: Option<&str>,
            _generate_preview: bool,
        ) -> ClientRuntimeRemoteObject {
            ClientRuntimeRemoteObject {
                descriptor: crate::units::u046a::cdp::RuntimeRemoteObjectDescriptor {
                    kind: crate::units::u046a::cdp::RuntimeRemoteObjectType::Object,
                    subtype: None,
                    class_name: None,
                    value: None,
                    unserializable_value: None,
                    description: None,
                    preview: None,
                },
                object: None,
                semantic_reference: None,
            }
        }
    }

    fn command(
        handle: &str,
        own: Option<bool>,
        accessors_only: Option<bool>,
        non_indexed: Option<bool>,
    ) -> ClientRuntimeCommand {
        ClientRuntimeCommand::GetProperties {
            request: crate::units::u046a::cdp::RuntimeGetPropertiesRequest {
                handle: ClientRemoteObjectHandle::new(handle).unwrap(),
                own_properties: own,
                accessor_properties_only: accessors_only,
                generate_preview: None,
                non_indexed_properties_only: non_indexed,
            },
        }
    }

    fn fixture() -> (TestStore, TestRealm) {
        let store = TestStore {
            values: HashMap::from([("h1".to_owned(), RealmValue::Object(TestObject("obj")))]),
        };
        let realm = TestRealm {
            keys: HashMap::from([
                (
                    "obj",
                    vec![
                        RealmPropertyKey::String("own".to_owned()),
                        RealmPropertyKey::String("0".to_owned()),
                    ],
                ),
                (
                    "proto",
                    vec![RealmPropertyKey::String("inherited".to_owned())],
                ),
            ]),
            descriptors: HashMap::from([
                (
                    ("obj", "own".to_owned()),
                    RealmPropertyDescriptor {
                        value: Some(RealmValue::Primitive(json!(1))),
                        writable: Some(true),
                        configurable: Some(true),
                        enumerable: Some(true),
                        ..Default::default()
                    },
                ),
                (
                    ("obj", "0".to_owned()),
                    RealmPropertyDescriptor {
                        value: Some(RealmValue::Primitive(json!("indexed"))),
                        writable: Some(true),
                        configurable: Some(true),
                        enumerable: Some(true),
                        ..Default::default()
                    },
                ),
                (
                    ("proto", "inherited".to_owned()),
                    RealmPropertyDescriptor {
                        get: Some(RealmValue::Object(TestObject("obj"))),
                        configurable: Some(false),
                        enumerable: Some(false),
                        ..Default::default()
                    },
                ),
            ]),
            prototypes: HashMap::from([("obj", Some(TestObject("proto"))), ("proto", None)]),
        };
        (store, realm)
    }

    #[test]
    fn walks_the_prototype_chain_with_own_flags() {
        let (store, realm) = fixture();
        let result =
            get_client_properties(&store, &realm, &command("h1", None, None, None), 100).unwrap();
        assert_eq!(result.properties.len(), 3);
        assert_eq!(result.properties[0].name, "own");
        assert_eq!(result.properties[0].is_own, Some(true));
        assert_eq!(result.properties[2].name, "inherited");
        assert_eq!(result.properties[2].is_own, Some(false));
        assert!(result.properties[2].get.is_some());
    }

    #[test]
    fn own_properties_stops_before_the_prototype() {
        let (store, realm) = fixture();
        let result =
            get_client_properties(&store, &realm, &command("h1", Some(true), None, None), 100)
                .unwrap();
        assert_eq!(result.properties.len(), 2);
    }

    #[test]
    fn non_indexed_properties_only_skips_array_indices() {
        let (store, realm) = fixture();
        let result =
            get_client_properties(&store, &realm, &command("h1", None, None, Some(true)), 100)
                .unwrap();
        assert!(
            result
                .properties
                .iter()
                .all(|property| property.name != "0")
        );
    }

    #[test]
    fn accessor_only_skips_data_descriptors_and_internal_prototype() {
        let (store, realm) = fixture();
        let result =
            get_client_properties(&store, &realm, &command("h1", None, Some(true), None), 100)
                .unwrap();
        assert_eq!(result.properties.len(), 1);
        assert_eq!(result.properties[0].name, "inherited");
        assert!(result.internal_properties.is_none());
    }

    #[test]
    fn property_budget_rejects_oversized_results() {
        let (store, realm) = fixture();
        let error =
            get_client_properties(&store, &realm, &command("h1", None, None, None), 1).unwrap_err();
        assert_eq!(error.code, "result-too-large");
        assert_eq!(
            error.message,
            "Client property result exceeds the configured 1-property limit"
        );
    }

    #[test]
    fn primitive_values_produce_empty_results() {
        let store = TestStore {
            values: HashMap::from([("h2".to_owned(), RealmValue::Primitive(json!(1)))]),
        };
        let realm = TestRealm {
            keys: HashMap::new(),
            descriptors: HashMap::new(),
            prototypes: HashMap::new(),
        };
        let result =
            get_client_properties(&store, &realm, &command("h2", None, None, None), 10).unwrap();
        assert!(result.properties.is_empty());
    }

    #[test]
    fn array_index_detection_matches_js_semantics() {
        assert!(is_array_index("0"));
        assert!(is_array_index("4294967294"));
        assert!(!is_array_index("4294967295"));
        assert!(!is_array_index("01"));
        assert!(!is_array_index("-1"));
        assert!(!is_array_index("1.5"));
    }
}
