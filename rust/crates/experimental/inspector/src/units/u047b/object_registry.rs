//! Realm-local retention and identity for live objects referenced by Inspector snapshots.
//!
//! JavaScript object identity, own-key inspection, and prototype traversal are engine
//! concepts. In Rust they are exposed through the narrow [`RealmObject`] facade: a native
//! JS engine adapter implements the three operations, while this module owns the exact
//! stable-handle, wrapper-depth, generation-commit, and global-registry semantics.

use dsh_prelude::uuid::Uuid;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::units::u046a::cordis::InspectorObjectReference;
use crate::units::u046a::ids::{InspectorObjectHandle, InspectorObjectRegistryId};

pub const REGISTRIES_SYMBOL: &str = "dsh.inspector.realm-object-registries";
pub const MAX_FIBER_WRAPPER_DEPTH: usize = 8;

/// Self-contained function sent through CDP to identify its `this` object in the inspected realm.
pub const IDENTIFY_REALM_OBJECT_FUNCTION: &str = concat!(
    "function () {\n",
    "  const table = globalThis[Symbol.for(\"dsh.inspector.realm-object-registries\")]\n",
    "  if (!(table instanceof Map)) return undefined\n",
    "  for (const registry of table.values()) {\n",
    "    const reference = registry.identify(this)\n",
    "    if (reference !== undefined) return reference\n",
    "  }\n",
    "  return undefined\n",
    "}"
);

/// One own property key observed by a JavaScript engine adapter.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum RealmObjectKey {
    String(String),
    Symbol(String),
}

/// Narrow JavaScript-object facade needed by the exact registry algorithm.
///
/// The engine adapter must return one canonical `Arc` allocation for one JavaScript
/// object identity; allocating independent Rust wrappers for the same object is not a
/// valid implementation because JavaScript `WeakMap` identity has no direct Rust value
/// equivalent. The adapter also owns hostile-proxy failure behavior for the two engine
/// operations below.
pub trait RealmObject: Send + Sync {
    /// Own keys exactly as `Reflect.ownKeys` reports them, in engine order.
    /// `Err` represents a hostile-proxy trap failure and is treated as unidentifiable.
    fn own_keys(&self) -> Result<Vec<RealmObjectKey>, ()>;
    /// Prototype exactly as `Object.getPrototypeOf` reports it.
    /// `Err` represents a hostile-proxy trap failure and is treated as unidentifiable.
    fn prototype(&self) -> Result<Option<Arc<dyn RealmObject>>, ()>;
}

struct RegistryTable {
    order: Vec<String>,
    registries: HashMap<String, Weak<RealmObjectRegistry>>,
}

impl RegistryTable {
    fn new() -> Self {
        Self {
            order: Vec::new(),
            registries: HashMap::new(),
        }
    }

    fn insert(&mut self, key: String, registry: Weak<RealmObjectRegistry>) {
        if !self.registries.contains_key(&key) {
            self.order.push(key.clone());
        }
        self.registries.insert(key, registry);
    }

    fn remove(&mut self, key: &str) {
        self.registries.remove(key);
        self.order.retain(|candidate| candidate != key);
    }

    fn snapshot(&self) -> Vec<Arc<RealmObjectRegistry>> {
        self.order
            .iter()
            .filter_map(|key| self.registries.get(key))
            .filter_map(Weak::upgrade)
            .collect()
    }
}

struct RegistryInner {
    known: HashMap<usize, InspectorObjectHandle>,
    retained: HashMap<InspectorObjectHandle, Arc<dyn RealmObject>>,
    next_handle: u64,
    disposed: bool,
}

/// One realm's bounded table of objects retained by its latest semantic snapshot.
pub struct RealmObjectRegistry {
    /// Realm-unique id carried by every reference from this registry.
    pub id: InspectorObjectRegistryId,
    inner: Mutex<RegistryInner>,
}

impl RealmObjectRegistry {
    /// Construct and publish a registry in this realm's registry table.
    pub fn new() -> Arc<Self> {
        let id = InspectorObjectRegistryId::new(Uuid::new_v4().to_string())
            .expect("UUIDs satisfy the opaque inspector id shape");
        let registry = Arc::new(Self {
            id: id.clone(),
            inner: Mutex::new(RegistryInner {
                known: HashMap::new(),
                retained: HashMap::new(),
                next_handle: 1,
                disposed: false,
            }),
        });
        registries()
            .lock()
            .expect("realm object registry table poisoned")
            .insert(id.as_str().to_owned(), Arc::downgrade(&registry));
        registry
    }

    /// Start one replacement generation.
    pub fn begin(self: &Arc<Self>) -> Result<RealmObjectGeneration, String> {
        if self.inner.lock().expect("registry poisoned").disposed {
            return Err("inspector: realm object registry is disposed".to_owned());
        }
        Ok(RealmObjectGeneration {
            owner: Arc::clone(self),
            retained: HashMap::new(),
            committed: false,
        })
    }

    /// Resolve one current opaque handle.
    pub fn resolve(&self, handle: &InspectorObjectHandle) -> Option<Arc<dyn RealmObject>> {
        self.inner
            .lock()
            .expect("registry poisoned")
            .retained
            .get(handle)
            .cloned()
    }

    /// Identify one object retained by the latest snapshot, following only single-key
    /// `then` wrapper prototype links for at most eight wrapper hops.
    pub fn identify(&self, value: &Arc<dyn RealmObject>) -> Option<InspectorObjectReference> {
        let mut candidate = Some(Arc::clone(value));
        for depth in 0..=MAX_FIBER_WRAPPER_DEPTH {
            let current = candidate?;
            let identity = object_identity(&current);
            let inner = self.inner.lock().expect("registry poisoned");
            if let Some(handle) = inner.known.get(&identity) {
                if inner
                    .retained
                    .get(handle)
                    .is_some_and(|retained| object_identity(retained) == identity)
                {
                    return Some(InspectorObjectReference {
                        registry_id: self.id.clone(),
                        handle: handle.clone(),
                    });
                }
            }
            drop(inner);
            let Ok(keys) = current.own_keys() else {
                return None;
            };
            if keys.len() != 1 || keys[0] != RealmObjectKey::String("then".to_owned()) {
                return None;
            }
            let Ok(prototype) = current.prototype() else {
                return None;
            };
            candidate = prototype;
            if candidate.is_none() {
                return None;
            }
            if depth == MAX_FIBER_WRAPPER_DEPTH {
                return None;
            }
        }
        None
    }

    /// Remove this registry from the realm and release all strong references.
    pub fn close(&self) {
        let mut inner = self.inner.lock().expect("registry poisoned");
        if inner.disposed {
            return;
        }
        inner.disposed = true;
        inner.retained.clear();
        registries()
            .lock()
            .expect("realm object registry table poisoned")
            .remove(self.id.as_str());
    }

    fn retain(
        &self,
        value: &Arc<dyn RealmObject>,
        next: &mut HashMap<InspectorObjectHandle, Arc<dyn RealmObject>>,
    ) -> InspectorObjectReference {
        let identity = object_identity(value);
        let mut inner = self.inner.lock().expect("registry poisoned");
        let handle = match inner.known.get(&identity) {
            Some(handle) => handle.clone(),
            None => {
                let handle = InspectorObjectHandle::new(format!("object-{}", inner.next_handle))
                    .expect("generated object handles satisfy the opaque id shape");
                inner.next_handle += 1;
                inner.known.insert(identity, handle.clone());
                handle
            }
        };
        drop(inner);
        next.insert(handle.clone(), Arc::clone(value));
        InspectorObjectReference {
            registry_id: self.id.clone(),
            handle,
        }
    }

    fn commit(&self, next: HashMap<InspectorObjectHandle, Arc<dyn RealmObject>>) {
        self.inner.lock().expect("registry poisoned").retained = next;
    }
}

impl Drop for RealmObjectRegistry {
    fn drop(&mut self) {
        registries()
            .lock()
            .expect("realm object registry table poisoned")
            .remove(self.id.as_str());
    }
}

/// Mutable object set assembled before one snapshot becomes visible.
pub struct RealmObjectGeneration {
    owner: Arc<RealmObjectRegistry>,
    retained: HashMap<InspectorObjectHandle, Arc<dyn RealmObject>>,
    committed: bool,
}

impl RealmObjectGeneration {
    /// Retain one object and obtain its stable opaque reference.
    pub fn retain(
        &mut self,
        value: Arc<dyn RealmObject>,
    ) -> Result<InspectorObjectReference, String> {
        if self.committed {
            return Err("inspector: realm object generation is already committed".to_owned());
        }
        Ok(self.owner.retain(&value, &mut self.retained))
    }

    /// Stop retaining an object omitted while bounding the pending snapshot.
    pub fn release(&mut self, handle: &InspectorObjectHandle) -> Result<(), String> {
        if self.committed {
            return Err("inspector: realm object generation is already committed".to_owned());
        }
        self.retained.remove(handle);
        Ok(())
    }

    /// Atomically replace the registry's retained set. Repeated commits are no-ops,
    /// matching the TypeScript transaction contract.
    pub fn commit(&mut self) {
        if self.committed {
            return;
        }
        self.committed = true;
        self.owner.commit(self.retained.clone());
    }
}

/// Build an expression that resolves one reference inside its owning realm.
pub fn realm_object_expression(reference: &InspectorObjectReference) -> String {
    format!(
        "globalThis[Symbol.for({})]?.get({})?.resolve({})",
        dsh_prelude::serde_json::to_string(REGISTRIES_SYMBOL)
            .expect("string serialization is infallible"),
        dsh_prelude::serde_json::to_string(reference.registry_id.as_str())
            .expect("string serialization is infallible"),
        dsh_prelude::serde_json::to_string(reference.handle.as_str())
            .expect("string serialization is infallible")
    )
}

/// Identify a retained object across all Inspector collectors in this realm.
pub fn identify_realm_object(value: &Arc<dyn RealmObject>) -> Option<InspectorObjectReference> {
    let snapshot: Vec<Arc<RealmObjectRegistry>> = registries()
        .lock()
        .expect("realm object registry table poisoned")
        .snapshot();
    for registry in snapshot {
        if let Some(reference) = registry.identify(value) {
            return Some(reference);
        }
    }
    None
}

fn registries() -> &'static Mutex<RegistryTable> {
    static REGISTRIES: OnceLock<Mutex<RegistryTable>> = OnceLock::new();
    REGISTRIES.get_or_init(|| Mutex::new(RegistryTable::new()))
}

fn object_identity(value: &Arc<dyn RealmObject>) -> usize {
    Arc::as_ptr(value) as *const () as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestObject {
        keys: Vec<RealmObjectKey>,
        prototype: Mutex<Option<Arc<dyn RealmObject>>>,
    }

    impl TestObject {
        fn leaf() -> Arc<dyn RealmObject> {
            Arc::new(Self {
                keys: Vec::new(),
                prototype: Mutex::new(None),
            })
        }

        fn then_wrapper(prototype: Arc<dyn RealmObject>) -> Arc<dyn RealmObject> {
            Arc::new(Self {
                keys: vec![RealmObjectKey::String("then".to_owned())],
                prototype: Mutex::new(Some(prototype)),
            })
        }
    }

    impl RealmObject for TestObject {
        fn own_keys(&self) -> Result<Vec<RealmObjectKey>, ()> {
            Ok(self.keys.clone())
        }

        fn prototype(&self) -> Result<Option<Arc<dyn RealmObject>>, ()> {
            Ok(self.prototype.lock().expect("test object").clone())
        }
    }

    #[test]
    fn retains_stable_identifiers_and_commits_atomically() {
        let registry = RealmObjectRegistry::new();
        let value = TestObject::leaf();
        let mut first = registry.begin().expect("open registry");
        let reference = first.retain(Arc::clone(&value)).expect("retain");
        assert_eq!(
            first.retain(Arc::clone(&value)).expect("stable retain"),
            reference
        );
        first.commit();
        first.commit();
        assert!(registry.resolve(&reference.handle).is_some());
        assert_eq!(registry.identify(&value), Some(reference.clone()));
        assert_eq!(identify_realm_object(&value), Some(reference.clone()));
        assert!(realm_object_expression(&reference).contains("Symbol.for"));

        let wrapper = TestObject::then_wrapper(Arc::clone(&value));
        assert_eq!(registry.identify(&wrapper), Some(reference.clone()));
        assert!(first.retain(TestObject::leaf()).is_err());
        assert!(first.release(&reference.handle).is_err());

        let mut second = registry.begin().expect("second generation");
        second.release(&reference.handle).expect("release");
        second.commit();
        assert!(registry.resolve(&reference.handle).is_none());
        registry.close();
        assert!(identify_realm_object(&value).is_none());
    }

    #[test]
    fn bounds_wrapper_depth() {
        let registry = RealmObjectRegistry::new();
        let mut value = TestObject::leaf();
        let mut generation = registry.begin().expect("generation");
        let reference = generation.retain(Arc::clone(&value)).expect("retain");
        generation.commit();
        for _ in 0..MAX_FIBER_WRAPPER_DEPTH {
            value = TestObject::then_wrapper(value);
        }
        assert_eq!(registry.identify(&value), Some(reference));
        value = TestObject::then_wrapper(value);
        assert_eq!(registry.identify(&value), None);
        registry.close();
    }
}
