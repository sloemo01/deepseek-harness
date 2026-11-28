//! Keyed group publication and incremental validation of rendering positions.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};

use crate::conversation::groups::{
    GroupKey, GroupOperation, GroupSnapshot, GroupUpdate, NodeKey, NodeReference, RenderEntry,
};

/// Identity-stable observable group snapshot handed to render readers.
pub struct ObservableGroupSnapshot<Data> {
    value: Arc<RwLock<Option<GroupSnapshot<Data>>>>,
    listeners: Arc<Mutex<HashMap<u64, Box<dyn FnMut() + Send>>>>,
    next_listener: Arc<Mutex<u64>>,
}

impl<Data> Clone for ObservableGroupSnapshot<Data> {
    fn clone(&self) -> Self {
        Self {
            value: Arc::clone(&self.value),
            listeners: Arc::clone(&self.listeners),
            next_listener: Arc::clone(&self.next_listener),
        }
    }
}

impl<Data> ObservableGroupSnapshot<Data> {
    fn new(value: Option<GroupSnapshot<Data>>) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: Arc::new(Mutex::new(0)),
        }
    }

    /// Read the latest published value. Unchanged values retain identity at the
    /// store level; cloning is explicit because Rust cannot hand out borrowed
    /// snapshots across lock lifetimes.
    pub fn snapshot(&self) -> Option<GroupSnapshot<Data>>
    where
        Data: Clone,
    {
        self.value.read().expect("group snapshot lock").clone()
    }

    /// Subscribe to post-commit publications. The listener is removed when the
    /// returned subscription is dropped.
    pub fn subscribe(&self, listener: impl FnMut() + Send + 'static) -> GroupSubscription {
        let id = {
            let mut next = self.next_listener.lock().expect("group listener id lock");
            *next += 1;
            *next
        };
        self.listeners
            .lock()
            .expect("group listeners lock")
            .insert(id, Box::new(listener));
        GroupSubscription {
            id,
            listeners: Arc::clone(&self.listeners),
        }
    }

    fn install_value(&self, value: Option<GroupSnapshot<Data>>) {
        *self.value.write().expect("group snapshot lock") = value;
    }

    fn notify(&self) {
        let mut listeners = self.listeners.lock().expect("group listeners lock");
        for listener in listeners.values_mut() {
            listener();
        }
    }
}

/// RAII unsubscribe handle returned by [`ObservableGroupSnapshot::subscribe`].
pub struct GroupSubscription {
    id: u64,
    listeners: Arc<Mutex<HashMap<u64, Box<dyn FnMut() + Send>>>>,
}

impl Drop for GroupSubscription {
    fn drop(&mut self) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.remove(&self.id);
        }
    }
}

/// Validation failure installing one grouping batch.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GroupStoreError {
    #[error("conversation group records and root references must correspond one-to-one")]
    RecordRootMismatch,
    #[error("conversation group \"{0}\" is still referenced")]
    RemovedGroupReferenced(GroupKey),
    #[error("conversation group \"{0}\" has no root reference")]
    UpsertWithoutRoot(GroupKey),
    #[error("conversation root references missing group \"{0}\"")]
    MissingRootGroup(GroupKey),
    #[error("conversation group \"{0}\" has duplicate root references")]
    DuplicateRootReference(GroupKey),
    #[error("conversation group \"{0}\" has duplicate upserts")]
    DuplicateUpsert(GroupKey),
    #[error("conversation group \"{0}\" has duplicate removals")]
    DuplicateRemoval(GroupKey),
    #[error("conversation group \"{0}\" cannot be removed because it is absent")]
    RemoveAbsent(GroupKey),
    #[error("conversation group \"{0}\" cannot be upserted and removed together")]
    UpsertAndRemove(GroupKey),
    #[error("conversation group references missing node \"{0}\"")]
    MissingNode(NodeKey),
    #[error("conversation node \"{0}\" has overlapping rendering positions")]
    OverlappingNode(NodeKey),
}

type Parts = HashSet<Option<String>>;

#[derive(Default)]
struct GroupChanges<Data> {
    upserts: HashMap<GroupKey, GroupSnapshot<Data>>,
    removes: HashSet<GroupKey>,
}

fn same_node_reference(left: &NodeReference, right: &NodeReference) -> bool {
    left.key == right.key && left.group_part == right.group_part
}

fn same_entry(left: &RenderEntry, right: &RenderEntry) -> bool {
    match (left, right) {
        (
            RenderEntry::Node {
                key: left_key,
                group_part: left_part,
            },
            RenderEntry::Node {
                key: right_key,
                group_part: right_part,
            },
        ) => left_key == right_key && left_part == right_part,
        (RenderEntry::Group { key: left_key }, RenderEntry::Group { key: right_key }) => {
            left_key == right_key
        }
        _ => false,
    }
}

fn reuse_references<Value>(
    previous: &[Value],
    next: &[Value],
    equal: impl Fn(&Value, &Value) -> bool,
) -> Vec<Value>
where
    Value: Clone,
{
    if previous.len() == next.len()
        && previous
            .iter()
            .zip(next)
            .all(|(left, right)| equal(left, right))
    {
        previous.to_vec()
    } else {
        next.to_vec()
    }
}

/// Validates a complete batch before installing group and root-list changes.
///
/// Group removal never deletes source nodes. Publications remain deferred until
/// [`publish`](Self::publish), so readers never observe a half-installed target.
pub struct ConversationGroupStore<Data> {
    root: Vec<RenderEntry>,
    root_groups: HashSet<GroupKey>,
    groups: HashMap<GroupKey, GroupSnapshot<Data>>,
    placements: HashMap<NodeKey, Parts>,
    sources: HashMap<GroupKey, ObservableGroupSnapshot<Data>>,
    dirty: HashSet<GroupKey>,
}

impl<Data> Default for ConversationGroupStore<Data> {
    fn default() -> Self {
        Self {
            root: Vec::new(),
            root_groups: HashSet::new(),
            groups: HashMap::new(),
            placements: HashMap::new(),
            sources: HashMap::new(),
            dirty: HashSet::new(),
        }
    }
}

impl<Data> ConversationGroupStore<Data>
where
    Data: Clone + PartialEq,
{
    /// Identity-stable ordered root references.
    pub fn entries(&self) -> &[RenderEntry] {
        &self.root
    }

    /// Observe one group without subscribing to the root sequence.
    pub fn group_source(&mut self, key: &GroupKey) -> ObservableGroupSnapshot<Data> {
        if let Some(source) = self.sources.get(key) {
            return source.clone();
        }
        let source = ObservableGroupSnapshot::new(self.groups.get(key).cloned());
        self.sources.insert(key.clone(), source.clone());
        source
    }

    /// Install one validated update without notifying readers.
    ///
    /// `node_exists` is the synchronous current-target reader narrowed to the
    /// only fact this store may enforce: whether the referenced node exists.
    pub fn prepare_and_install(
        &mut self,
        update: GroupUpdate<Data>,
        node_exists: impl Fn(&NodeKey) -> bool,
    ) -> Result<(), GroupStoreError> {
        let next_root = match &update.entries {
            None => self.root.clone(),
            Some(entries) => reuse_references(&self.root, entries, same_entry),
        };
        let next_root_groups = if next_root == self.root {
            self.root_groups.clone()
        } else {
            collect_root_groups(&next_root)?
        };
        let GroupChanges { upserts, removes } = self.collect_changes(&update)?;
        let replace_references = matches!(update.groups, GroupOperation::Replace { .. });
        let size = self.groups.len() - removes.len()
            + upserts
                .keys()
                .filter(|key| !self.groups.contains_key(*key))
                .count();
        if size != next_root_groups.len() {
            return Err(GroupStoreError::RecordRootMismatch);
        }
        for key in &removes {
            if next_root_groups.contains(key) {
                return Err(GroupStoreError::RemovedGroupReferenced(key.clone()));
            }
        }
        for key in upserts.keys() {
            if !next_root_groups.contains(key) {
                return Err(GroupStoreError::UpsertWithoutRoot(key.clone()));
            }
        }
        if next_root_groups != self.root_groups {
            for key in &next_root_groups {
                if !upserts.contains_key(key) && !self.groups.contains_key(key) {
                    return Err(GroupStoreError::MissingRootGroup(key.clone()));
                }
            }
        }

        let mut affected_parts: HashMap<NodeKey, Parts> = HashMap::new();
        let remove_reference = |affected_parts: &mut HashMap<NodeKey, Parts>,
                                placements: &HashMap<NodeKey, Parts>,
                                reference: &NodeReference| {
            let parts = affected_parts
                .entry(reference.key.clone())
                .or_insert_with(|| placements.get(&reference.key).cloned().unwrap_or_default());
            parts.remove(&reference.group_part);
        };
        let add_reference = |affected_parts: &mut HashMap<NodeKey, Parts>,
                             placements: &HashMap<NodeKey, Parts>,
                             reference: &NodeReference|
         -> Result<(), GroupStoreError> {
            if !node_exists(&reference.key) {
                return Err(GroupStoreError::MissingNode(reference.key.clone()));
            }
            let parts = affected_parts
                .entry(reference.key.clone())
                .or_insert_with(|| placements.get(&reference.key).cloned().unwrap_or_default());
            if parts.contains(&reference.group_part)
                || (reference.group_part.is_none() && !parts.is_empty())
                || parts.contains(&None)
            {
                return Err(GroupStoreError::OverlappingNode(reference.key.clone()));
            }
            parts.insert(reference.group_part.clone());
            Ok(())
        };

        if replace_references || next_root != self.root {
            for entry in &self.root {
                if let Some(reference) = entry.node_reference() {
                    remove_reference(&mut affected_parts, &self.placements, &reference);
                }
            }
        }
        for key in &removes {
            if let Some(group) = self.groups.get(key) {
                for member in &group.members {
                    remove_reference(&mut affected_parts, &self.placements, member);
                }
            }
        }
        for (key, next) in &upserts {
            if let Some(previous) = self.groups.get(key)
                && (replace_references || previous.members != next.members)
            {
                for member in &previous.members {
                    remove_reference(&mut affected_parts, &self.placements, member);
                }
            }
        }
        if replace_references || next_root != self.root {
            for entry in &next_root {
                if let Some(reference) = entry.node_reference() {
                    add_reference(&mut affected_parts, &self.placements, &reference)?;
                }
            }
        }
        for (key, next) in &upserts {
            let members_changed = self
                .groups
                .get(key)
                .is_none_or(|previous| previous.members != next.members);
            if replace_references || members_changed {
                for member in &next.members {
                    add_reference(&mut affected_parts, &self.placements, member)?;
                }
            }
        }

        for (key, parts) in affected_parts {
            if parts.is_empty() {
                self.placements.remove(&key);
            } else {
                self.placements.insert(key, parts);
            }
        }
        for key in removes {
            self.groups.remove(&key);
            self.dirty.insert(key.clone());
            if let Some(source) = self.sources.get(&key) {
                source.install_value(None);
            }
        }
        for (key, next) in upserts {
            if self.groups.get(&key) == Some(&next) {
                continue;
            }
            self.groups.insert(key.clone(), next.clone());
            self.dirty.insert(key.clone());
            if let Some(source) = self.sources.get(&key) {
                source.install_value(Some(next));
            }
        }
        self.root = next_root;
        self.root_groups = next_root_groups;
        Ok(())
    }

    /// Publish changed group sources after all related target data has been installed.
    pub fn publish(&mut self) {
        let keys: Vec<_> = self.dirty.drain().collect();
        for key in keys {
            if let Some(source) = self.sources.get(&key) {
                source.notify();
            }
        }
    }

    /// Remove grouping without deleting its source nodes; publication remains deferred.
    pub fn clear(&mut self) -> Result<(), GroupStoreError> {
        self.prepare_and_install(
            GroupUpdate {
                entries: Some(Vec::new()),
                groups: GroupOperation::Replace {
                    snapshots: Vec::new(),
                },
            },
            |_| false,
        )
    }

    fn collect_changes(
        &self,
        update: &GroupUpdate<Data>,
    ) -> Result<GroupChanges<Data>, GroupStoreError> {
        let mut upserts = HashMap::new();
        let mut removes = HashSet::new();
        fn add_snapshot<Data>(
            groups: &HashMap<GroupKey, GroupSnapshot<Data>>,
            upserts: &mut HashMap<GroupKey, GroupSnapshot<Data>>,
            snapshot: &GroupSnapshot<Data>,
        ) -> Result<(), GroupStoreError>
        where
            Data: Clone + PartialEq,
        {
            if upserts.contains_key(&snapshot.key) {
                return Err(GroupStoreError::DuplicateUpsert(snapshot.key.clone()));
            }
            if let Some(previous) = groups.get(&snapshot.key) {
                let members =
                    reuse_references(&previous.members, &snapshot.members, same_node_reference);
                let next = if previous.data == snapshot.data && previous.members == members {
                    previous.clone()
                } else {
                    GroupSnapshot {
                        key: snapshot.key.clone(),
                        data: snapshot.data.clone(),
                        members,
                    }
                };
                upserts.insert(snapshot.key.clone(), next);
            } else {
                upserts.insert(snapshot.key.clone(), snapshot.clone());
            }
            Ok(())
        }

        match &update.groups {
            GroupOperation::Replace { snapshots } => {
                for snapshot in snapshots {
                    add_snapshot(&self.groups, &mut upserts, snapshot)?;
                }
                for key in self.groups.keys() {
                    if !upserts.contains_key(key) {
                        removes.insert(key.clone());
                    }
                }
            }
            GroupOperation::Apply {
                upserts: list,
                removes: removals,
            } => {
                for snapshot in list {
                    add_snapshot(&self.groups, &mut upserts, snapshot)?;
                }
                for key in removals {
                    if removes.contains(key) {
                        return Err(GroupStoreError::DuplicateRemoval(key.clone()));
                    }
                    if !self.groups.contains_key(key) {
                        return Err(GroupStoreError::RemoveAbsent(key.clone()));
                    }
                    if upserts.contains_key(key) {
                        return Err(GroupStoreError::UpsertAndRemove(key.clone()));
                    }
                    removes.insert(key.clone());
                }
            }
        }
        Ok(GroupChanges { upserts, removes })
    }
}
fn collect_root_groups(entries: &[RenderEntry]) -> Result<HashSet<GroupKey>, GroupStoreError> {
    let mut keys = HashSet::new();
    for entry in entries {
        let RenderEntry::Group { key } = entry else {
            continue;
        };
        if !keys.insert(key.clone()) {
            return Err(GroupStoreError::DuplicateRootReference(key.clone()));
        }
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(key: &str) -> RenderEntry {
        RenderEntry::node(key, None)
    }

    fn member(key: &str) -> NodeReference {
        NodeReference {
            key: key.into(),
            group_part: None,
        }
    }

    fn group(key: &str, members: Vec<NodeReference>) -> GroupSnapshot<serde_json::Value> {
        GroupSnapshot {
            key: key.into(),
            data: json!({}),
            members,
        }
    }

    #[test]
    fn replace_installs_entries_and_defers_publication() {
        let mut store = ConversationGroupStore::default();
        let key = GroupKey::from("g");
        let source = store.group_source(&key);
        store
            .prepare_and_install(
                GroupUpdate {
                    entries: Some(vec![RenderEntry::group("g"), node("n2")]),
                    groups: GroupOperation::Replace {
                        snapshots: vec![group("g", vec![member("n1")])],
                    },
                },
                |_| true,
            )
            .unwrap();
        assert_eq!(source.snapshot(), Some(group("g", vec![member("n1")])));

        let notifications = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = std::sync::Arc::clone(&notifications);
        let _subscription = source.subscribe(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });

        let replacement = group("g", vec![member("n3")]);
        store
            .prepare_and_install(
                GroupUpdate {
                    entries: None,
                    groups: GroupOperation::Apply {
                        upserts: vec![replacement.clone()],
                        removes: vec![],
                    },
                },
                |_| true,
            )
            .unwrap();
        assert_eq!(source.snapshot(), Some(replacement.clone()));
        assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 0);
        store.publish();
        assert_eq!(notifications.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn overlapping_whole_and_part_positions_are_rejected() {
        let mut store: ConversationGroupStore<serde_json::Value> =
            ConversationGroupStore::default();
        let mut partial = member("n1");
        partial.group_part = Some("part".into());
        let error = store
            .prepare_and_install(
                GroupUpdate {
                    entries: Some(vec![RenderEntry::group("g")]),
                    groups: GroupOperation::Replace {
                        snapshots: vec![group("g", vec![member("n1"), partial])],
                    },
                },
                |_| true,
            )
            .unwrap_err();
        assert_eq!(error, GroupStoreError::OverlappingNode("n1".into()));
    }
}
