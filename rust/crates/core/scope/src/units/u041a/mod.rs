//! Scoped-context primitive and insertion-ordered scope-aware registry storage.
//!
//! Ported from `packages/core/scope/src/{index,store}.ts`.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Errors returned by scope hierarchy and named-entry operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeError {
    Cycle,
    AlreadyBound,
    DuplicateEntry(String),
}

impl std::fmt::Display for ScopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cycle => write!(f, "dsh-scope: scope parent link would form a cycle"),
            Self::AlreadyBound => write!(
                f,
                "dsh-scope: scope key is already bound to a parent; re-linking requires the binding returned by the original bind"
            ),
            Self::DuplicateEntry(name) => write!(f, "dsh-scope: duplicate named entry \"{name}\""),
        }
    }
}

impl std::error::Error for ScopeError {}

/// An opaque, identity-compared scope key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopeKey(u64);

static NEXT_SCOPE_KEY: AtomicU64 = AtomicU64::new(1);

impl ScopeKey {
    /// Mint a fresh unique scope key.
    pub fn new() -> Self {
        Self(NEXT_SCOPE_KEY.fetch_add(1, Ordering::Relaxed))
    }

    /// Raw numeric identifier for diagnostics and tracing.
    pub fn id(self) -> u64 {
        self.0
    }
}

impl Default for ScopeKey {
    fn default() -> Self {
        Self::new()
    }
}

/// Owned parent-chain registry for scope keys (avoids hidden global state).
#[derive(Debug, Default, Clone)]
pub struct ScopeGraph {
    parents: Arc<RwLock<HashMap<ScopeKey, ScopeKey>>>,
}

/// Privileged handle that alone may re-link a bound scope key to a new parent.
#[derive(Debug, Clone)]
pub struct ScopeParentBinding {
    graph: ScopeGraph,
    key: ScopeKey,
}

impl ScopeParentBinding {
    /// Re-link the bound key to a different parent with cycle checking.
    pub fn rebind(&self, next_parent: ScopeKey) -> Result<(), ScopeError> {
        self.graph.link_scope_parent(self.key, next_parent)
    }

    /// The bound child scope key.
    pub fn key(&self) -> ScopeKey {
        self.key
    }
}

impl ScopeGraph {
    pub fn new() -> Self {
        Self::default()
    }

    fn link_scope_parent(&self, key: ScopeKey, parent: ScopeKey) -> Result<(), ScopeError> {
        let mut guard = self.parents.write().expect("scope graph lock poisoned");
        let mut cursor = Some(parent);
        while let Some(curr) = cursor {
            if curr == key {
                return Err(ScopeError::Cycle);
            }
            cursor = guard.get(&curr).copied();
        }
        guard.insert(key, parent);
        Ok(())
    }

    /// Bind `parent` as `key`'s enclosing scope once.
    pub fn bind_scope_parent(
        &self,
        key: ScopeKey,
        parent: ScopeKey,
    ) -> Result<ScopeParentBinding, ScopeError> {
        {
            let guard = self.parents.read().expect("scope graph lock poisoned");
            if guard.contains_key(&key) {
                return Err(ScopeError::AlreadyBound);
            }
        }
        self.link_scope_parent(key, parent)?;
        Ok(ScopeParentBinding {
            graph: self.clone(),
            key,
        })
    }

    /// Read one key's enclosing scope.
    pub fn scope_parent_of(&self, key: ScopeKey) -> Option<ScopeKey> {
        self.parents
            .read()
            .expect("scope graph lock poisoned")
            .get(&key)
            .copied()
    }

    /// Chain from a key to its root ancestor, nearest-first: `[key, parent, grandparent, ...]`.
    pub fn scope_chain_of(&self, key: Option<ScopeKey>) -> Vec<ScopeKey> {
        let guard = self.parents.read().expect("scope graph lock poisoned");
        let mut chain = Vec::new();
        let mut cursor = key;
        while let Some(curr) = cursor {
            chain.push(curr);
            cursor = guard.get(&curr).copied();
        }
        chain
    }

    /// Check whether a listener tagged with `listener_tag` should receive an event
    /// dispatched to `dispatch_key`.
    ///
    /// Untagged listeners (`None`) are admitted globally; tagged listeners are admitted
    /// if their tag matches `dispatch_key` or any of its ancestors (events flow up, never down).
    pub fn admits(&self, dispatch_key: Option<ScopeKey>, listener_tag: Option<ScopeKey>) -> bool {
        let Some(tag) = listener_tag else {
            return true;
        };
        let guard = self.parents.read().expect("scope graph lock poisoned");
        let mut cursor = dispatch_key;
        while let Some(curr) = cursor {
            if curr == tag {
                return true;
            }
            cursor = guard.get(&curr).copied();
        }
        false
    }

    /// Build a routing-only event carrier for `dispatch_key`.
    pub fn scope_target(&self, dispatch_key: Option<ScopeKey>) -> ScopeCarrier {
        ScopeCarrier {
            graph: self.clone(),
            key: dispatch_key,
        }
    }
}

/// Routing-only event receiver carrying an optional scope key and ancestor filter.
#[derive(Debug, Clone)]
pub struct ScopeCarrier {
    graph: ScopeGraph,
    key: Option<ScopeKey>,
}

impl ScopeCarrier {
    /// The carrier's routing key, or `None` for an unkeyed carrier.
    pub fn key(&self) -> Option<ScopeKey> {
        self.key
    }

    /// Returns whether a listener registered in `listener_scope` is admitted.
    pub fn admits_listener(&self, listener_scope: Option<ScopeKey>) -> bool {
        self.graph.admits(self.key, listener_scope)
    }
}

/// One scope's aggregate contribution to a registry.
pub trait ScopeLayer {
    fn is_empty(&self) -> bool;
}

/// Insertion-ordered named entries with duplicate detection and idempotent removal.
#[derive(Debug, Clone)]
pub struct NamedEntries<V> {
    order: Vec<String>,
    map: HashMap<String, V>,
}

impl<V> Default for NamedEntries<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> NamedEntries<V> {
    pub fn new() -> Self {
        Self {
            order: Vec::new(),
            map: HashMap::new(),
        }
    }

    pub fn insert(&mut self, name: impl Into<String>, value: V) -> Result<(), ScopeError> {
        let name = name.into();
        if self.map.contains_key(&name) {
            return Err(ScopeError::DuplicateEntry(name));
        }
        self.order.push(name.clone());
        self.map.insert(name, value);
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Option<V> {
        let removed = self.map.remove(name)?;
        self.order.retain(|k| k != name);
        Some(removed)
    }

    pub fn get(&self, name: &str) -> Option<&V> {
        self.map.get(name)
    }

    pub fn has(&self, name: &str) -> bool {
        self.map.contains_key(name)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &V)> {
        self.order
            .iter()
            .filter_map(|k| self.map.get(k).map(|v| (k.as_str(), v)))
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.order.iter().filter_map(|k| self.map.get(k))
    }
}

/// Insertion-ordered anonymous entries with independent registration identity.
#[derive(Debug, Clone)]
pub struct AnonymousEntries<V> {
    next_id: u64,
    entries: BTreeMap<u64, V>,
}

impl<V> Default for AnonymousEntries<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> AnonymousEntries<V> {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            entries: BTreeMap::new(),
        }
    }

    pub fn append(&mut self, value: V) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.entries.insert(id, value);
        id
    }

    pub fn remove(&mut self, id: u64) -> Option<V> {
        self.entries.remove(&id)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.values()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Global and exact-scope layers for a scope-aware registry.
pub struct ScopedLayers<L: ScopeLayer> {
    graph: ScopeGraph,
    pub global: L,
    scoped: HashMap<ScopeKey, L>,
    create_layer: Box<dyn Fn(Option<ScopeKey>) -> L + Send + Sync>,
}

impl<L: ScopeLayer> ScopedLayers<L> {
    pub fn new(
        graph: ScopeGraph,
        create_layer: impl Fn(Option<ScopeKey>) -> L + Send + Sync + 'static,
    ) -> Self {
        let global = create_layer(None);
        Self {
            graph,
            global,
            scoped: HashMap::new(),
            create_layer: Box::new(create_layer),
        }
    }

    /// Chain-blind lookup of an exact scope's own overlay without creating one.
    pub fn peek(&self, scope: Option<ScopeKey>) -> Option<&L> {
        let key = scope?;
        self.scoped.get(&key)
    }

    /// Existing overlays along the scope's parent chain, farthest ancestor first
    /// and the exact scope last.
    pub fn chain_layers(&self, scope: Option<ScopeKey>) -> Vec<&L> {
        let mut chain = self.graph.scope_chain_of(scope);
        chain.reverse();
        chain
            .into_iter()
            .filter_map(|key| self.scoped.get(&key))
            .collect()
    }

    /// Mutable access to a scope's layer (creating it if absent).
    pub fn layer_mut(&mut self, scope: Option<ScopeKey>) -> &mut L {
        match scope {
            None => &mut self.global,
            Some(key) => {
                let factory = &self.create_layer;
                self.scoped.entry(key).or_insert_with(|| factory(Some(key)))
            }
        }
    }

    /// Reclaim a scoped layer if it has become completely empty.
    pub fn prune_if_empty(&mut self, scope: Option<ScopeKey>) {
        if let Some(key) = scope
            && self.scoped.get(&key).is_some_and(ScopeLayer::is_empty)
        {
            self.scoped.remove(&key);
        }
    }

    /// Materialize global named entries followed by scope-chain shadows,
    /// farthest ancestor first, so the nearest scope wins a name.
    pub fn merge<V: Clone>(
        &self,
        scope: Option<ScopeKey>,
        pick: impl Fn(&L) -> &NamedEntries<V>,
    ) -> Vec<(String, V)> {
        let mut order: Vec<String> = Vec::new();
        let mut map: HashMap<String, V> = HashMap::new();
        for (k, v) in pick(&self.global).entries() {
            order.push(k.to_owned());
            map.insert(k.to_owned(), v.clone());
        }
        for layer in self.chain_layers(scope) {
            for (k, v) in pick(layer).entries() {
                if !map.contains_key(k) {
                    order.push(k.to_owned());
                }
                map.insert(k.to_owned(), v.clone());
            }
        }
        order
            .into_iter()
            .filter_map(|k| map.remove(&k).map(|v| (k, v)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestLayer {
        names: NamedEntries<i32>,
    }

    impl ScopeLayer for TestLayer {
        fn is_empty(&self) -> bool {
            self.names.is_empty()
        }
    }

    #[test]
    fn scope_parent_chain_and_cycle_rejection() {
        let graph = ScopeGraph::new();
        let root = ScopeKey::new();
        let mid = ScopeKey::new();
        let leaf = ScopeKey::new();

        let binding = graph.bind_scope_parent(mid, root).unwrap();
        graph.bind_scope_parent(leaf, mid).unwrap();
        assert_eq!(graph.scope_chain_of(Some(leaf)), vec![leaf, mid, root]);
        assert_eq!(
            graph.bind_scope_parent(root, leaf).unwrap_err(),
            ScopeError::Cycle
        );
        assert_eq!(
            graph.bind_scope_parent(mid, root).unwrap_err(),
            ScopeError::AlreadyBound
        );
        assert_eq!(binding.rebind(leaf).unwrap_err(), ScopeError::Cycle);

        // Events flow up the chain, never down.
        let carrier = graph.scope_target(Some(leaf));
        assert!(carrier.admits_listener(None));
        assert!(carrier.admits_listener(Some(leaf)));
        assert!(carrier.admits_listener(Some(mid)));
        assert!(carrier.admits_listener(Some(root)));

        let mid_carrier = graph.scope_target(Some(mid));
        assert!(!mid_carrier.admits_listener(Some(leaf)));
        assert!(mid_carrier.admits_listener(Some(root)));
    }

    #[test]
    fn scoped_layers_merge_nearest_wins() {
        let graph = ScopeGraph::new();
        let parent = ScopeKey::new();
        let child = ScopeKey::new();
        graph.bind_scope_parent(child, parent).unwrap();

        let mut layers = ScopedLayers::new(graph, |_| TestLayer {
            names: NamedEntries::new(),
        });
        layers.global.names.insert("a", 1).unwrap();
        layers.global.names.insert("b", 2).unwrap();
        layers
            .layer_mut(Some(parent))
            .names
            .insert("b", 20)
            .unwrap();
        layers
            .layer_mut(Some(child))
            .names
            .insert("b", 200)
            .unwrap();
        layers
            .layer_mut(Some(child))
            .names
            .insert("c", 300)
            .unwrap();

        let merged = layers.merge(Some(child), |l| &l.names);
        assert_eq!(
            merged,
            vec![
                ("a".to_owned(), 1),
                ("b".to_owned(), 200),
                ("c".to_owned(), 300),
            ]
        );
    }
}
