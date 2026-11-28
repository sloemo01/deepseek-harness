//! Migration unit `u090c`: in-process Typert service/context/resource registry.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use dsh_typert_protocol::units::u089b::*;

/// Registered lookup declaration plus package ownership.
#[derive(Clone, Debug)]
pub struct RegisteredLookup {
    pub package: String,
    pub declaration: LookupDeclaration,
}

#[derive(Clone, Debug)]
pub struct RegisteredContext {
    pub package: String,
    pub declaration: ContextDeclaration,
}

#[derive(Clone, Debug)]
pub struct RegisteredResource {
    pub package: String,
    pub declaration: ResourceDeclaration,
}

#[derive(Clone, Debug)]
pub struct RegisteredInvocation {
    pub package: String,
    pub descriptor: InvocationDescriptor,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegistrySnapshot {
    pub lookups: Vec<String>,
    pub contexts: Vec<String>,
    pub resources: Vec<String>,
    pub invocations: Vec<String>,
    pub endpoints: Vec<String>,
}

#[derive(Default)]
struct RegistryState {
    packages: HashSet<String>,
    schemas: HashSet<String>,
    lookups: HashMap<String, RegisteredLookup>,
    lookup_wires: HashMap<String, String>,
    contexts: HashMap<String, RegisteredContext>,
    resources: HashMap<String, RegisteredResource>,
    invocations: HashMap<String, RegisteredInvocation>,
    endpoints: HashMap<String, String>,
}

/// Atomic lifetime-owned registry. Registration is an effect; dropping its handle disposes it.
#[derive(Default)]
pub struct TypertRegistry {
    state: RwLock<RegistryState>,
}

pub struct TypertRegistration {
    registry: Arc<TypertRegistry>,
    manifest: TypertManifest,
    active: bool,
}

impl Drop for TypertRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

impl TypertRegistration {
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let mut state = self
            .registry
            .state
            .write()
            .expect("typert registry poisoned");
        let key = typert_package_key(&self.manifest.package, &self.manifest.face);
        state.packages.remove(&key);
        for schema in &self.manifest.schemas {
            if let Some(name) = schema.get("name").and_then(Value::as_str) {
                state.schemas.remove(name);
            }
        }
        for lookup in &self.manifest.lookups {
            state.lookups.remove(&lookup.name);
            state.lookup_wires.remove(&lookup.wire);
        }
        for context in &self.manifest.contexts {
            state.contexts.remove(&context.name);
        }
        for resource in &self.manifest.resources {
            state.resources.remove(&resource.name);
        }
        for invocation in &self.manifest.invocations {
            state.invocations.remove(&invocation.id);
            state.endpoints.remove(&typert_endpoint(invocation));
        }
    }
}

fn schema_name(schema: &Value) -> Result<&str, String> {
    schema
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "typert: schema declarations require a non-empty name".into())
}

impl TypertRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Atomically validate and install one manifest. Any conflict rejects the whole batch.
    pub fn register(
        self: &Arc<Self>,
        manifest: TypertManifest,
    ) -> Result<TypertRegistration, String> {
        validate_manifest(&manifest)?;
        let package_key = typert_package_key(&manifest.package, &manifest.face);
        let mut state = self.state.write().expect("typert registry poisoned");
        if state.packages.contains(&package_key) {
            return Err(format!(
                "typert: package face \"{package_key}\" is already registered"
            ));
        }
        let mut schema_names = HashSet::new();
        for schema in &manifest.schemas {
            let name = schema_name(schema)?;
            if !schema_names.insert(name.to_owned()) {
                return Err(format!(
                    "typert: duplicate schema \"{name}\" in package \"{}\"",
                    manifest.package
                ));
            }
            if state.schemas.contains(name) {
                return Err(format!("typert: schema \"{name}\" is already registered"));
            }
        }
        for lookup in &manifest.lookups {
            if state.lookups.contains_key(&lookup.name) {
                return Err(format!(
                    "typert: lookup \"{}\" is already registered",
                    lookup.name
                ));
            }
            if let Some(existing) = state.lookup_wires.get(&lookup.wire) {
                if existing != &lookup.name {
                    return Err(format!(
                        "typert: lookup wire \"{}\" is already bound to \"{existing}\"",
                        lookup.wire
                    ));
                }
            }
        }
        for context in &manifest.contexts {
            if state.contexts.contains_key(&context.name) {
                return Err(format!(
                    "typert: context \"{}\" is already registered",
                    context.name
                ));
            }
        }
        for resource in &manifest.resources {
            if state.resources.contains_key(&resource.name) {
                return Err(format!(
                    "typert: resource \"{}\" is already registered",
                    resource.name
                ));
            }
        }
        for invocation in &manifest.invocations {
            if state.invocations.contains_key(&invocation.id) {
                return Err(format!(
                    "typert: invocation \"{}\" is already registered",
                    invocation.id
                ));
            }
            let endpoint = typert_endpoint(invocation);
            if state.endpoints.contains_key(&endpoint) {
                return Err(format!(
                    "typert: endpoint \"{endpoint}\" is already registered"
                ));
            }
        }

        state.packages.insert(package_key);
        for schema in &manifest.schemas {
            state.schemas.insert(schema_name(schema)?.to_owned());
        }
        for lookup in &manifest.lookups {
            state
                .lookup_wires
                .insert(lookup.wire.clone(), lookup.name.clone());
            state.lookups.insert(
                lookup.name.clone(),
                RegisteredLookup {
                    package: manifest.package.clone(),
                    declaration: lookup.clone(),
                },
            );
        }
        for context in &manifest.contexts {
            state.contexts.insert(
                context.name.clone(),
                RegisteredContext {
                    package: manifest.package.clone(),
                    declaration: context.clone(),
                },
            );
        }
        for resource in &manifest.resources {
            state.resources.insert(
                resource.name.clone(),
                RegisteredResource {
                    package: manifest.package.clone(),
                    declaration: resource.clone(),
                },
            );
        }
        for invocation in &manifest.invocations {
            state
                .endpoints
                .insert(typert_endpoint(invocation), invocation.id.clone());
            state.invocations.insert(
                invocation.id.clone(),
                RegisteredInvocation {
                    package: manifest.package.clone(),
                    descriptor: invocation.clone(),
                },
            );
        }
        Ok(TypertRegistration {
            registry: self.clone(),
            manifest,
            active: true,
        })
    }

    pub fn lookup(&self, name: &str) -> Option<RegisteredLookup> {
        self.state
            .read()
            .expect("typert registry poisoned")
            .lookups
            .get(name)
            .cloned()
    }
    pub fn lookup_wire(&self, wire: &str) -> Option<String> {
        self.state
            .read()
            .expect("typert registry poisoned")
            .lookup_wires
            .get(wire)
            .cloned()
    }
    pub fn context(&self, name: &str) -> Option<RegisteredContext> {
        self.state
            .read()
            .expect("typert registry poisoned")
            .contexts
            .get(name)
            .cloned()
    }
    pub fn resource(&self, name: &str) -> Option<RegisteredResource> {
        self.state
            .read()
            .expect("typert registry poisoned")
            .resources
            .get(name)
            .cloned()
    }
    pub fn invocation(&self, id: &str) -> Option<RegisteredInvocation> {
        self.state
            .read()
            .expect("typert registry poisoned")
            .invocations
            .get(id)
            .cloned()
    }

    /// Resolve `/namespace/method`, distinguishing absence from ambiguity.
    pub fn endpoint(
        &self,
        namespace: &str,
        method: &str,
    ) -> Result<Option<RegisteredInvocation>, String> {
        validate_wire_name("namespace", namespace)?;
        validate_wire_name("method", method)?;
        let endpoint = format!("{namespace}/{method}");
        let state = self.state.read().expect("typert registry poisoned");
        let Some(id) = state.endpoints.get(&endpoint) else {
            return Ok(None);
        };
        Ok(state.invocations.get(id).cloned())
    }

    pub fn snapshot(&self) -> RegistrySnapshot {
        let state = self.state.read().expect("typert registry poisoned");
        let mut sorted = |values: Vec<String>| {
            let mut values = values;
            values.sort();
            values
        };
        RegistrySnapshot {
            lookups: sorted(state.lookups.keys().cloned().collect()),
            contexts: sorted(state.contexts.keys().cloned().collect()),
            resources: sorted(state.resources.keys().cloned().collect()),
            invocations: sorted(state.invocations.keys().cloned().collect()),
            endpoints: sorted(state.endpoints.keys().cloned().collect()),
        }
    }
}
