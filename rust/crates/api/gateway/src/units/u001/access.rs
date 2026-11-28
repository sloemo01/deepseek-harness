//! Resource resolution for non-owner access decisions.
//!
//! This is a faithful Rust port of `packages/api/gateway/src/access.ts`. Reader
//! and resolver ordering is significant: registry defaults are installed first,
//! lookup/context identities replace them by kind, and method-declared readers
//! replace both while preserving first-kind position.

use crate::units::u001::types::{
    CancelToken, InvocationDescriptor, InvocationParameterDescriptor, InvocationReceiver,
    JsonObject, RemoteAccessResource,
};
use dsh_prelude::serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// Inputs supplied to a registered default resource resolver.
pub struct ResourceResolveInput<'a> {
    /// Named wire arguments after boundary validation.
    pub args: &'a JsonObject,
    /// Ordered parameter descriptions from the method descriptor.
    pub parameters: &'a [InvocationParameterDescriptor],
}

/// JavaScript-level result of a resource reader or resolver. `Absent` is the
/// exact analogue of `undefined`; `Value::Null` remains a present JSON null and
/// is therefore malformed as a resource identity.
#[derive(Clone, Debug, PartialEq)]
pub enum ResourceValue {
    /// JavaScript `undefined`: no identity was produced.
    Absent,
    /// A present JSON value or list of identities.
    Value(Value),
}

impl From<Value> for ResourceValue {
    fn from(value: Value) -> Self {
        Self::Value(value)
    }
}

/// Default resource resolver registered for one resource kind.
pub type ResourceResolver =
    Arc<dyn for<'a> Fn(ResourceResolveInput<'a>) -> Result<ResourceValue, String> + Send + Sync>;

/// One positional argument visible to a resource reader. JavaScript's
/// `undefined` is distinct from JSON null, and the cancellation slot carries
/// the live Host token rather than a JSON value.
#[derive(Clone, Debug)]
pub enum ResourceArgument {
    /// JavaScript `undefined` at an omitted optional parameter position.
    Absent,
    /// A validated JSON argument or wire identity.
    Value(Value),
    /// The invocation cancellation token at the declared cancellation position.
    Cancellation(CancelToken),
}

/// Method- or event-declared resource reader.
pub type ResourceReader =
    Arc<dyn Fn(&[ResourceArgument]) -> Result<ResourceValue, String> + Send + Sync>;

/// Ordered reader set. Order is part of the resource list observed by access
/// deciders, so registration order is preserved rather than sorted by key.
pub type ResourceReaders = Vec<(String, ResourceReader)>;

/// Resource declaration mirrored from the Typert registry.
#[derive(Clone)]
pub struct ResourceDeclaration {
    /// Resource kind.
    pub kind: String,
    /// Default top-level field read when no resolver is present.
    pub field: String,
    /// Optional custom resolver.
    pub resolve: Option<ResourceResolver>,
}

impl fmt::Debug for ResourceDeclaration {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("ResourceDeclaration")
            .field("kind", &self.kind)
            .field("field", &self.field)
            .field("resolve", &self.resolve.as_ref().map(|_| "<resolver>"))
            .finish()
    }
}

/// Lookup provider resource projection used before lookup resolution.
#[derive(Clone, Debug)]
pub struct LookupResourceDeclaration {
    /// Provider key.
    pub key: String,
    /// Resource kind this provider's identity names.
    pub resource: Option<String>,
}

/// Context provider resource projection used before Context resolution.
#[derive(Clone, Debug)]
pub struct ContextResourceDeclaration {
    /// Provider key.
    pub key: String,
    /// Resource kind this provider's identity names.
    pub resource: Option<String>,
}

/// Narrow facade over the Typert registry owned by another migration unit.
#[derive(Clone, Debug, Default)]
pub struct AccessRegistry {
    /// Registered resource kinds in declaration order.
    pub resources: Vec<ResourceDeclaration>,
    /// Lookup providers by key.
    pub lookups: HashMap<String, LookupResourceDeclaration>,
    /// Context Host providers by key.
    pub contexts: HashMap<String, ContextResourceDeclaration>,
}

/// Resource ids one source produced, or malformed identity data.
#[derive(Clone, Debug)]
enum ResourceIds {
    Ids(Vec<Value>),
    Invalid,
}

impl ResourceIds {
    fn absent() -> Self {
        Self::Ids(Vec::new())
    }
}

fn global() -> Vec<RemoteAccessResource> {
    vec![RemoteAccessResource::global()]
}

/// Resolve the resources one call touches.
///
/// Returns `None` precisely where the TypeScript implementation returns
/// `undefined`: a reader or resolver throws, a reader returns an empty list, a
/// default resolver yields an array, or an id is missing/malformed.
pub fn call_resources(
    registry: &AccessRegistry,
    readers: Option<&ResourceReaders>,
    descriptor: &InvocationDescriptor,
    args: &JsonObject,
    signal: &CancelToken,
) -> Option<Vec<RemoteAccessResource>> {
    let mut order = Vec::<String>::new();
    let mut sources = HashMap::<String, ResourceIds>::new();

    let mut positional_args: Vec<ResourceArgument> = descriptor
        .parameters
        .iter()
        .map(|parameter| {
            args.get(&parameter.wire)
                .cloned()
                .map_or(ResourceArgument::Absent, ResourceArgument::Value)
        })
        .collect();
    if descriptor.cancellation {
        positional_args.push(ResourceArgument::Cancellation(signal.clone()));
    }

    for declaration in &registry.resources {
        remember_kind(&mut order, &declaration.kind);
        let ids = if let Some(resolve) = &declaration.resolve {
            match resolve(ResourceResolveInput {
                args,
                parameters: &descriptor.parameters,
            }) {
                Ok(ResourceValue::Absent) => ResourceIds::absent(),
                Ok(ResourceValue::Value(Value::Array(_))) => ResourceIds::Invalid,
                Ok(ResourceValue::Value(id)) => ResourceIds::Ids(vec![id]),
                Err(_) => ResourceIds::Invalid,
            }
        } else {
            match default_field_id(descriptor, args, &declaration.field) {
                None => ResourceIds::absent(),
                Some(Value::Array(_)) => ResourceIds::Invalid,
                Some(id) => ResourceIds::Ids(vec![id]),
            }
        };
        sources.insert(declaration.kind.clone(), ids);
    }

    for (kind, ids) in lookup_resources(registry, descriptor, args) {
        remember_kind(&mut order, &kind);
        sources.insert(kind, ResourceIds::Ids(ids));
    }

    if let Some(readers) = readers {
        for (kind, reader) in readers {
            remember_kind(&mut order, kind);
            let ids = read_reader(|| reader(&positional_args), false);
            sources.insert(kind.clone(), ids);
        }
    }

    let mut resources = Vec::new();
    for kind in order {
        let ids = sources
            .get(&kind)
            .cloned()
            .unwrap_or_else(ResourceIds::absent);
        if !collect(&mut resources, &kind, ids) {
            return None;
        }
    }
    Some(if resources.is_empty() {
        global()
    } else {
        resources
    })
}

/// Resolve resources touched by one forwarded notification. Without declared
/// readers the notification touches only the global resource; a declared reader
/// that yields no identity invalidates the notification rather than widening it.
pub fn event_resources(
    readers: Option<&ResourceReaders>,
    args: &[ResourceArgument],
) -> Option<Vec<RemoteAccessResource>> {
    if readers.is_none_or(|readers| readers.is_empty()) {
        return Some(global());
    }
    let mut resources = Vec::new();
    for (kind, reader) in readers? {
        if !collect(&mut resources, kind, read_reader(|| reader(args), true)) {
            return None;
        }
    }
    Some(resources)
}

fn remember_kind(order: &mut Vec<String>, kind: &str) {
    if !order.iter().any(|candidate| candidate == kind) {
        order.push(kind.to_owned());
    }
}

/// Resource ids lookup parameters and Context identity name, per resource kind:
/// Context identity first, then lookup parameters in descriptor order.
fn lookup_resources(
    registry: &AccessRegistry,
    descriptor: &InvocationDescriptor,
    args: &JsonObject,
) -> Vec<(String, Vec<Value>)> {
    let mut ids = Vec::<(String, Vec<Value>)>::new();
    fn add(ids: &mut Vec<(String, Vec<Value>)>, kind: String, id: Value) {
        if let Some((_, existing)) = ids.iter_mut().find(|(candidate, _)| *candidate == kind) {
            existing.push(id);
        } else {
            ids.push((kind, vec![id]));
        }
    }
    if let InvocationReceiver::Context { context, wire, .. } = &descriptor.invocation {
        if let Some(kind) = registry
            .contexts
            .get(context)
            .and_then(|provider| provider.resource.clone())
        {
            // A missing Context identity is malformed rather than absent: the
            // TypeScript lookup reads the missing property as `undefined` and
            // `collect` rejects it instead of widening the call to global.
            add(
                &mut ids,
                kind,
                args.get(wire).cloned().unwrap_or(Value::Null),
            );
        }
    }
    for parameter in &descriptor.parameters {
        let Some(lookup) = &parameter.lookup else {
            continue;
        };
        let Some(kind) = registry
            .lookups
            .get(lookup)
            .and_then(|provider| provider.resource.clone())
        else {
            continue;
        };
        if let Some(id) = args.get(&parameter.wire) {
            add(&mut ids, kind, id.clone());
        }
    }
    ids
}

fn read_reader(
    reader: impl FnOnce() -> Result<ResourceValue, String>,
    absent_is_invalid: bool,
) -> ResourceIds {
    let Ok(value) = reader() else {
        return ResourceIds::Invalid;
    };
    match value {
        ResourceValue::Absent => {
            if absent_is_invalid {
                ResourceIds::Invalid
            } else {
                ResourceIds::absent()
            }
        }
        ResourceValue::Value(Value::Array(items)) if items.is_empty() => ResourceIds::Invalid,
        ResourceValue::Value(Value::Array(items)) => ResourceIds::Ids(items),
        ResourceValue::Value(scalar) => ResourceIds::Ids(vec![scalar]),
    }
}

/// Append one kind's resource ids; false when any is malformed.
fn collect(resources: &mut Vec<RemoteAccessResource>, kind: &str, ids: ResourceIds) -> bool {
    let ResourceIds::Ids(ids) = ids else {
        return false;
    };
    for id in ids {
        let Value::String(id) = id else {
            return false;
        };
        if id.is_empty() {
            return false;
        }
        resources.push(RemoteAccessResource {
            kind: kind.to_owned(),
            id: Some(id),
        });
    }
    true
}

/// The default field: a top-level argument, else that field of the first object argument.
fn default_field_id(
    descriptor: &InvocationDescriptor,
    args: &JsonObject,
    field: &str,
) -> Option<Value> {
    if descriptor
        .parameters
        .iter()
        .any(|parameter| parameter.wire == field)
    {
        return args.get(field).cloned();
    }
    for parameter in &descriptor.parameters {
        let Some(Value::Object(object)) = args.get(&parameter.wire) else {
            continue;
        };
        return object.get(field).cloned();
    }
    None
}
