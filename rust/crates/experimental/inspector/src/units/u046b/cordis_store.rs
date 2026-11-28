//! Validated latest-value Cordis tree store consumed independently by CDP and query adapters.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::units::u046a::cordis::{
    CordisInspectionTree, CordisRuntimeConnection, CordisRuntimeTree, CordisTreeNode,
    CordisTreeSnapshot, CordisTreeSourceSnapshot, InspectorObjectReference,
    parse_cordis_tree_snapshot, project_cordis_runtime_tree,
};
use crate::units::u046a::ids::{
    InspectorObjectHandle, InspectorSourceGeneration, InspectorSourceId,
};
use crate::units::u046a::protocol::InspectorSourceDescriptor;

use super::hub::{IngestedInspectorRecord, InspectorRecordConsumer};

pub const CORDIS_TREE_TOPIC: &str = "cordis/tree";

/// Routed Worker snapshot retaining its complete source-generation descriptor.
pub type CordisTreeSourceSnapshotRouted = CordisTreeSourceSnapshot<InspectorSourceDescriptor>;
pub type CordisInspectionTreeRouted = CordisInspectionTree<InspectorSourceDescriptor>;

/// One object-backed tree node with its owning source generation.
#[derive(Clone, Debug, PartialEq)]
pub struct CordisTreeObjectRoute {
    pub source: InspectorSourceDescriptor,
    pub snapshot: CordisTreeSnapshot,
    pub connection: CordisRuntimeConnection,
    pub node: CordisTreeNode,
}

/// Store mutation consumed by presentation adapters.
#[derive(Clone, Debug, PartialEq)]
pub enum CordisTreeStoreEvent {
    SnapshotChanged { source: InspectorSourceDescriptor },
    SourceDisconnected { source: InspectorSourceDescriptor },
}

/// Independent bounds for live tree size and retained disconnected snapshots.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CordisTreeStoreOptions {
    pub max_nodes: usize,
    pub max_disconnected_trees: usize,
}

#[derive(Clone, Debug)]
struct StoredTree {
    source: InspectorSourceDescriptor,
    snapshot: CordisTreeSnapshot,
    connection: CordisRuntimeConnection,
    nodes_by_object: HashMap<String, CordisTreeNode>,
}

/// Validated latest-value store independent of CDP connection state.
pub struct CordisTreeStore {
    options: CordisTreeStoreOptions,
    trees: HashMap<String, StoredTree>,
    admission_order: Vec<String>,
    disconnected: VecDeque<String>,
    listeners: Vec<Box<dyn Fn(&CordisTreeStoreEvent) + Send>>,
}

impl CordisTreeStore {
    pub fn new(options: CordisTreeStoreOptions) -> Self {
        Self {
            options,
            trees: HashMap::new(),
            admission_order: Vec::new(),
            disconnected: VecDeque::new(),
            listeners: Vec::new(),
        }
    }

    /// Read all current realm snapshots in source admission order.
    pub fn snapshots(&self) -> Vec<CordisTreeSourceSnapshotRouted> {
        self.admission_order
            .iter()
            .filter_map(|key| self.trees.get(key))
            .map(|tree| CordisTreeSourceSnapshot {
                source: tree.source.clone(),
                snapshot: tree.snapshot.clone(),
                connection: tree.connection.clone(),
            })
            .collect()
    }

    /// Compose the common realm model into Host and Client slots.
    pub fn tree(&self) -> CordisInspectionTreeRouted {
        let snapshots = self.snapshots();
        CordisInspectionTree {
            host: snapshots
                .iter()
                .find(|tree| {
                    matches!(
                        tree.source.kind,
                        crate::units::u046a::cordis::CordisRuntimeSourceKind::Host
                    )
                })
                .cloned(),
            clients: snapshots
                .into_iter()
                .filter(|tree| {
                    matches!(
                        tree.source.kind,
                        crate::units::u046a::cordis::CordisRuntimeSourceKind::Client
                    )
                })
                .collect(),
        }
    }

    /// Read a detached semantic tree without object-routing or CDP identifiers.
    pub fn read_tree(&self) -> CordisRuntimeTree {
        project_cordis_runtime_tree(&self.tree())
    }

    /// Resolve a source-local object reference to its semantic tree node.
    pub fn resolve_object(
        &self,
        source: &InspectorSourceDescriptor,
        reference: &InspectorObjectReference,
    ) -> Option<CordisTreeObjectRoute> {
        let tree = self.trees.get(source.source_id.as_str())?;
        if tree.source.generation != source.generation
            || matches!(
                tree.connection,
                CordisRuntimeConnection::Disconnected { .. }
            )
        {
            return None;
        }
        let node = tree.nodes_by_object.get(&object_key(reference))?;
        Some(route(tree, node))
    }

    /// Resolve a source-local object without requiring the source's presentation fields.
    pub fn resolve_object_identity(
        &self,
        source_id: &InspectorSourceId,
        generation: &InspectorSourceGeneration,
        reference: &InspectorObjectReference,
    ) -> Option<CordisTreeObjectRoute> {
        let tree = self.trees.get(source_id.as_str())?;
        if tree.source.generation != *generation
            || matches!(
                tree.connection,
                CordisRuntimeConnection::Disconnected { .. }
            )
        {
            return None;
        }
        let node = tree.nodes_by_object.get(&object_key(reference))?;
        Some(route(tree, node))
    }

    /// Resolve a live reference when only its source realm kind is known.
    pub fn resolve_object_in_kind(
        &self,
        kind: crate::units::u046a::cordis::CordisRuntimeSourceKind,
        reference: &InspectorObjectReference,
    ) -> Option<CordisTreeObjectRoute> {
        for key in &self.admission_order {
            let Some(tree) = self.trees.get(key) else {
                continue;
            };
            if tree.source.kind != kind
                || matches!(
                    tree.connection,
                    CordisRuntimeConnection::Disconnected { .. }
                )
            {
                continue;
            }
            if let Some(node) = tree.nodes_by_object.get(&object_key(reference)) {
                return Some(route(tree, node));
            }
        }
        None
    }

    /// Subscribe to accepted tree replacements and source availability changes.
    pub fn subscribe(&mut self, listener: Box<dyn Fn(&CordisTreeStoreEvent) + Send>) -> usize {
        self.listeners.push(listener);
        self.listeners.len() - 1
    }

    fn latest(
        &self,
        source: &InspectorSourceDescriptor,
        records: &[IngestedInspectorRecord],
    ) -> Option<CordisTreeSnapshot> {
        let mut snapshot: Option<CordisTreeSnapshot> = None;
        for record in records {
            if record.topic != CORDIS_TREE_TOPIC {
                continue;
            }
            if let Ok(candidate) =
                parse_cordis_tree_snapshot(&record.payload, self.options.max_nodes)
            {
                if snapshot
                    .as_ref()
                    .is_none_or(|current| candidate.revision > current.revision)
                {
                    snapshot = Some(candidate);
                }
            }
        }
        let snapshot = snapshot?;
        let current = self.trees.get(source.source_id.as_str());
        if current.is_some_and(|current| {
            current.source.generation == source.generation
                && current.snapshot.revision >= snapshot.revision
        }) {
            return current.map(|current| current.snapshot.clone());
        }
        Some(snapshot)
    }

    fn install(
        &mut self,
        source: &InspectorSourceDescriptor,
        snapshot: CordisTreeSnapshot,
    ) -> bool {
        let key = source.source_id.to_string();
        if let Some(current) = self.trees.get(&key) {
            if current.source.generation == source.generation
                && current.snapshot == snapshot
                && matches!(current.connection, CordisRuntimeConnection::Connected)
            {
                return false;
            }
        } else {
            self.admission_order.push(key.clone());
        }
        self.disconnected.retain(|candidate| candidate != &key);
        let nodes_by_object = tree_nodes(&snapshot.root)
            .into_iter()
            .map(|node| {
                (
                    object_key_parts(&snapshot.object_registry_id, node.object_handle()),
                    node,
                )
            })
            .collect();
        self.trees.insert(
            key,
            StoredTree {
                source: source.clone(),
                snapshot,
                connection: CordisRuntimeConnection::Connected,
                nodes_by_object,
            },
        );
        true
    }

    fn remove(&mut self, source_id: &str) -> bool {
        self.disconnected.retain(|candidate| candidate != source_id);
        self.admission_order
            .retain(|candidate| candidate != source_id);
        self.trees.remove(source_id).is_some()
    }

    fn emit(&self, event: CordisTreeStoreEvent) {
        for listener in &self.listeners {
            listener(&event);
        }
    }
}

impl InspectorRecordConsumer for CordisTreeStore {
    fn topics(&self) -> HashSet<String> {
        HashSet::from([CORDIS_TREE_TOPIC.to_owned()])
    }

    /// Replace all retained state for one source generation.
    fn replace(&mut self, source: &InspectorSourceDescriptor, records: &[IngestedInspectorRecord]) {
        let next = self.latest(source, records);
        let changed = match next {
            None => self.remove(source.source_id.as_str()),
            Some(snapshot) => self.install(source, snapshot),
        };
        if changed {
            self.emit(CordisTreeStoreEvent::SnapshotChanged {
                source: source.clone(),
            });
        }
    }

    /// Apply later state replacements, ignoring unrelated observation topics.
    fn append(&mut self, source: &InspectorSourceDescriptor, records: &[IngestedInspectorRecord]) {
        if let Some(next) = self.latest(source, records) {
            if self.install(source, next) {
                self.emit(CordisTreeStoreEvent::SnapshotChanged {
                    source: source.clone(),
                });
            }
        }
    }

    /// Freeze a closed source generation's last tree and invalidate its object routes.
    fn close(&mut self, source: &InspectorSourceDescriptor, reason: &str) {
        let key = source.source_id.to_string();
        let Some(current) = self.trees.get(&key) else {
            return;
        };
        if current.source.generation != source.generation
            || matches!(
                current.connection,
                CordisRuntimeConnection::Disconnected { .. }
            )
        {
            return;
        }
        if let Some(current) = self.trees.get_mut(&key) {
            current.connection = CordisRuntimeConnection::Disconnected {
                reason: reason.to_owned(),
            };
        }
        self.disconnected.retain(|candidate| candidate != &key);
        self.disconnected.push_back(key.clone());
        while self.disconnected.len() > self.options.max_disconnected_trees {
            let Some(oldest) = self.disconnected.pop_front() else {
                break;
            };
            self.remove(&oldest);
        }
        self.emit(CordisTreeStoreEvent::SourceDisconnected {
            source: source.clone(),
        });
    }
}

fn route(tree: &StoredTree, node: &CordisTreeNode) -> CordisTreeObjectRoute {
    CordisTreeObjectRoute {
        source: tree.source.clone(),
        snapshot: tree.snapshot.clone(),
        connection: tree.connection.clone(),
        node: node.clone(),
    }
}

fn object_key(reference: &InspectorObjectReference) -> String {
    object_key_parts(&reference.registry_id, &reference.handle)
}

fn object_key_parts(
    registry: &crate::units::u046a::ids::InspectorObjectRegistryId,
    handle: &InspectorObjectHandle,
) -> String {
    format!("{}\0{}", registry, handle)
}

fn tree_nodes(root: &CordisTreeNode) -> Vec<CordisTreeNode> {
    let mut nodes = Vec::new();
    let mut pending = vec![root.clone()];
    while let Some(node) = pending.pop() {
        let children: Vec<_> = node.children().to_vec();
        nodes.push(node);
        pending.extend(children.into_iter().rev());
    }
    nodes
}
