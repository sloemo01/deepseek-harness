//! Chat table order following root references and group membership, independently of row data.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::units::u068b::format::inspector_preview;
use crate::units::u068b::table::{InspectorRecord, InspectorRow};

use super::chat_types::{
    ChatNode, ChatNodeStore, ChatSnapshot, ConversationBindingFacade, ConversationGroupedView,
    ConversationLocation, GroupSnapshot, ObjectHandle, RenderEntry,
};
use super::objects::{ChatObjectIndex, InspectorObjects};
use super::observable::{ObservableSubscription, ObservableValue};
use super::reveal_target::{InspectorChatTarget, InspectorPickTarget};
use super::scene::match_chat_node_row;

const COLUMN_FIELDS: [&str; 2] = ["key", "kind"];

fn node_record(node: &ChatNode, group_part: Option<&str>) -> InspectorRecord {
    let mut record = InspectorRecord {
        kind: node.kind.clone(),
        identity: node.key.clone(),
        location: node.location.label(),
        time: None,
        value: node.to_json(),
        summary: Some(inspector_preview(&node.to_json(), &COLUMN_FIELDS)),
        collapsed_summary: None,
    };
    if let Some(part) = group_part {
        record.identity = format!("{}#{part}", node.key);
    }
    record
}

fn group_to_json(group: &GroupSnapshot) -> serde_json::Value {
    serde_json::json!({
        "key": group.key,
        "data": group.data.value,
        "members": group.members.iter().map(|member| {
            serde_json::json!({
                "kind": "node",
                "key": member.key,
                "groupPart": member.group_part,
            })
        }).collect::<Vec<_>>(),
    })
}

fn group_record(group: &GroupSnapshot) -> InspectorRecord {
    let value = group_to_json(group);
    InspectorRecord {
        kind: "group".to_owned(),
        identity: group.key.clone(),
        location: String::new(),
        time: None,
        summary: Some(inspector_preview(&value, &COLUMN_FIELDS)),
        value,
        collapsed_summary: None,
    }
}

/// Independently observable row record source. Native object handles stay outside
/// the serialized record but retain the same row/object mapping as the oracle.
pub struct InspectorRecordSource {
    value: ObservableValue<Option<InspectorRecord>>,
    object: Mutex<Option<ObjectHandle>>,
    keepalive: Mutex<Vec<Box<dyn Any + Send>>>,
}

impl InspectorRecordSource {
    fn new(value: Option<InspectorRecord>, object: Option<ObjectHandle>) -> Arc<Self> {
        Arc::new(Self {
            value: ObservableValue::new(value),
            object: Mutex::new(object),
            keepalive: Mutex::new(Vec::new()),
        })
    }

    pub fn get_snapshot(&self) -> Option<InspectorRecord> {
        self.value.get()
    }

    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> ObservableSubscription {
        self.value.subscribe(listener)
    }

    pub fn object_handle(&self) -> Option<ObjectHandle> {
        self.object.lock().expect("row object poisoned").clone()
    }

    fn set(&self, value: Option<InspectorRecord>, object: Option<ObjectHandle>) {
        *self.object.lock().expect("row object poisoned") = object;
        self.value.set(value);
    }

    fn keep(&self, subscription: impl Any + Send) {
        self.keepalive
            .lock()
            .expect("row source keepalive poisoned")
            .push(Box::new(subscription));
    }
}

struct ChatNodeModelInner {
    rows: ObservableValue<Vec<InspectorRow>>,
    sources: HashMap<String, Arc<InspectorRecordSource>>,
    group_stops: HashMap<String, ObservableSubscription>,
    entries: Option<Arc<Vec<RenderEntry>>>,
    order: Option<Arc<Vec<String>>>,
    keys: Option<Vec<String>>,
    anchors: Option<Vec<u64>>,
    node_store: Option<ChatNodeStore>,
    grouped: Option<ConversationGroupedView>,
    subscribers: usize,
    disconnect: Option<Box<dyn Fn() + Send + Sync>>,
    queued: bool,
    targets: Vec<(String, InspectorChatTarget)>,
}

impl Default for ChatNodeModelInner {
    fn default() -> Self {
        Self {
            rows: ObservableValue::new(Vec::new()),
            sources: HashMap::new(),
            group_stops: HashMap::new(),
            entries: None,
            order: None,
            keys: None,
            anchors: None,
            node_store: None,
            grouped: None,
            subscribers: 0,
            disconnect: None,
            queued: false,
            targets: Vec::new(),
        }
    }
}

/// Observes structural Chat changes while visible rows observe their own Node or Group.
pub struct ChatNodeModel {
    binding: Arc<dyn ConversationBindingFacade>,
    object_index: Arc<Mutex<ChatObjectIndex>>,
    inner: Mutex<ChatNodeModelInner>,
}

impl ChatNodeModel {
    pub fn new(binding: Arc<dyn ConversationBindingFacade>) -> Arc<Self> {
        let object_index = Arc::new(Mutex::new(ChatObjectIndex::new(binding.clone())));
        let model = Arc::new(Self {
            binding,
            object_index,
            inner: Mutex::new(ChatNodeModelInner::default()),
        });
        model.refresh(false);
        model
    }

    /// Stable flattened group/node order.
    pub fn get_snapshot(&self) -> Vec<InspectorRow> {
        self.inner.lock().expect("chat model poisoned").rows.get()
    }

    /// Read a loaded row without adding a structural subscription.
    pub fn row(&self, key: &str) -> Option<Arc<InspectorRecordSource>> {
        self.inner
            .lock()
            .expect("chat model poisoned")
            .sources
            .get(key)
            .cloned()
    }

    /// Bind object references and publication updates to the inspected Session.
    pub fn objects(self: &Arc<Self>, session_id: impl Into<String>) -> InspectorObjects {
        let weak = Arc::downgrade(self);
        let row_object = Arc::new(move |key: &str| {
            let model = weak.upgrade()?;
            let object = model.row(key)?.object_handle()?;
            let target = model
                .inner
                .lock()
                .expect("chat model poisoned")
                .targets
                .iter()
                .find(|(row_key, _)| row_key == key)
                .map(|(_, target)| target.clone())?;
            Some((object, target))
        })
            as Arc<dyn Fn(&str) -> Option<(ObjectHandle, InspectorChatTarget)> + Send + Sync>;
        let weak = Arc::downgrade(self);
        let targets = Arc::new(move || {
            weak.upgrade().map_or_else(Vec::new, |model| {
                model
                    .inner
                    .lock()
                    .expect("chat model poisoned")
                    .targets
                    .clone()
            })
        })
            as Arc<dyn Fn() -> Vec<(String, InspectorChatTarget)> + Send + Sync>;
        InspectorObjects::new(
            session_id.into(),
            self.object_index.clone(),
            row_object,
            targets,
        )
    }

    /// Match a picked Chat object against the current table, including folded children.
    pub fn pick(self: &Arc<Self>, target: &InspectorPickTarget) -> Option<String> {
        self.refresh(true);
        let targets = self
            .inner
            .lock()
            .expect("chat model poisoned")
            .targets
            .clone();
        match_chat_node_row(target, &targets)
    }

    /// Subscribe to structural invalidation. The first observer activates the Chat
    /// target; the last release disconnects snapshot and group membership observers.
    pub fn subscribe(
        self: &Arc<Self>,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> ChatNodeModelSubscription {
        let rows = self.inner.lock().expect("chat model poisoned").rows.clone();
        let row_subscription = rows.subscribe(listener);
        let mut inner = self.inner.lock().expect("chat model poisoned");
        if inner.subscribers == 0 {
            let weak = Arc::downgrade(self);
            inner.disconnect = Some(self.binding.subscribe_snapshot(Box::new(move || {
                if let Some(model) = weak.upgrade() {
                    model.refresh(false);
                }
            })));
            self.binding.activate("chat");
            inner.subscribers = 1;
            drop(inner);
            self.refresh(true);
        } else {
            inner.subscribers += 1;
        }
        ChatNodeModelSubscription {
            model: self.clone(),
            _row_subscription: row_subscription,
        }
    }

    fn release(&self) {
        let mut inner = self.inner.lock().expect("chat model poisoned");
        if inner.subscribers == 0 {
            return;
        }
        inner.subscribers -= 1;
        if inner.subscribers == 0 {
            if let Some(disconnect) = inner.disconnect.take() {
                disconnect();
            }
            inner.group_stops.clear();
        }
    }

    /// Process a membership invalidation queued by a group source. Native hosts call
    /// this from their microtask/executor queue; logic itself remains synchronous.
    pub fn flush_scheduled(self: &Arc<Self>) {
        let should = {
            let mut inner = self.inner.lock().expect("chat model poisoned");
            let should = inner.queued && inner.subscribers > 0;
            inner.queued = false;
            should
        };
        if should {
            self.refresh(true);
        }
    }

    fn schedule(self: &Arc<Self>) {
        let mut inner = self.inner.lock().expect("chat model poisoned");
        if !inner.queued {
            inner.queued = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn append_node(
        self: &Arc<Self>,
        chat: &Option<ChatSnapshot>,
        new_sources: &mut HashMap<String, Arc<InspectorRecordSource>>,
        rows: &mut Vec<InspectorRow>,
        targets: &mut Vec<(String, InspectorChatTarget)>,
        key: &str,
        group_part: Option<String>,
        parent: Option<String>,
    ) {
        let row_key = format!("node:{key}:{}", group_part.clone().unwrap_or_default());
        let location = chat
            .as_ref()
            .and_then(|chat| chat.nodes.get(key))
            .map(|node| node.location.clone());
        let (turn, step) = location
            .as_ref()
            .map(ConversationLocation::coordinates)
            .unwrap_or((None, None));
        targets.push((
            row_key.clone(),
            InspectorChatTarget {
                node_key: Some(key.to_owned()),
                group_part: group_part.clone(),
                turn,
                step,
                ..InspectorChatTarget::default()
            },
        ));
        let depth = usize::from(parent.is_some());
        rows.push(InspectorRow {
            key: row_key.clone(),
            parent,
            depth,
            disclosure: None,
        });
        if let Some(existing) = self
            .inner
            .lock()
            .expect("chat model poisoned")
            .sources
            .get(&row_key)
            .cloned()
        {
            new_sources.insert(row_key, existing);
            return;
        }
        let Some(chat_snapshot) = chat.clone() else {
            return;
        };
        let node = chat_snapshot.nodes.get(key);
        let initial = node
            .as_deref()
            .map(|node| node_record(node, group_part.as_deref()));
        let object = node.as_ref().map(|node| node.object.clone());
        let source = InspectorRecordSource::new(initial, object);
        let weak_source = Arc::downgrade(&source);
        let nodes_store = chat_snapshot.nodes.clone();
        let key_owned = key.to_owned();
        let part = group_part.clone();
        let weak_nodes = nodes_store.downgrade();
        let subscription = nodes_store.subscribe_key(key, move || {
            let Some(source) = weak_source.upgrade() else {
                return;
            };
            let Some(nodes_inner) = weak_nodes.upgrade() else {
                return;
            };
            let node = ChatNodeStore::from_inner(nodes_inner).get(&key_owned);
            source.set(
                node.as_deref()
                    .map(|node| node_record(node, part.as_deref())),
                node.as_ref().map(|node| node.object.clone()),
            );
        });
        source.keep(subscription);
        new_sources.insert(row_key, source);
    }

    /// Reconcile structure with the current Conversation snapshot. This follows the
    /// oracle's identity shortcut: content-only keyed updates never rebuild rows.
    pub fn refresh(self: &Arc<Self>, force: bool) {
        let snapshot = self.binding.snapshot();
        let chat = snapshot.chat.clone();
        let grouped = snapshot.grouped.clone();
        let nodes = chat
            .as_ref()
            .map(|chat| chat.nodes.values())
            .unwrap_or_default();
        let keys: Option<Vec<String>> = chat
            .as_ref()
            .map(|_| nodes.iter().map(|node| node.key.clone()).collect());
        let anchors: Option<Vec<u64>> = chat
            .as_ref()
            .map(|_| nodes.iter().map(|node| node.anchor_seq).collect());
        let entries_arc = grouped.as_ref().map(ConversationGroupedView::entries);

        {
            let mut inner = self.inner.lock().expect("chat model poisoned");
            let same_keys = match (&keys, &inner.keys) {
                (None, None) => true,
                (Some(keys), Some(old)) => {
                    keys.len() == old.len()
                        && keys.iter().enumerate().all(|(index, key)| {
                            Some(key) == old.get(index)
                                && anchors.as_ref().and_then(|anchors| anchors.get(index))
                                    == inner.anchors.as_ref().and_then(|old| old.get(index))
                        })
                }
                _ => false,
            };
            let same_order = match (&inner.order, chat.as_ref().map(|chat| &chat.order)) {
                (None, None) => true,
                (Some(old), Some(next)) => Arc::ptr_eq(old, next),
                _ => false,
            };
            let same_store = match (&inner.node_store, chat.as_ref().map(|chat| &chat.nodes)) {
                (None, None) => true,
                (Some(old), Some(next)) => old.same_store(next),
                _ => false,
            };
            let same_grouped = match (&inner.grouped, &grouped) {
                (None, None) => true,
                (Some(old), Some(next)) => old.same_view(next),
                _ => false,
            };
            let same_entries = match (&inner.entries, &entries_arc) {
                (None, None) => true,
                (Some(old), Some(next)) => Arc::ptr_eq(old, next),
                _ => false,
            };
            if !force && same_order && same_store && same_keys && same_grouped && same_entries {
                return;
            }
            if !same_grouped {
                inner.group_stops.clear();
                inner.sources.clear();
            }
            if !same_store {
                inner.sources.clear();
            }
        }

        let mut rows = Vec::new();
        let mut targets = Vec::new();
        let mut active_groups = HashSet::new();
        let mut new_sources: HashMap<String, Arc<InspectorRecordSource>> = HashMap::new();
        let mut keepalive: Vec<(String, Box<dyn Any + Send>)> = Vec::new();

        let entries: Vec<RenderEntry> = if let Some(entries) = &entries_arc {
            entries.as_ref().clone()
        } else {
            chat.as_ref()
                .map(|chat| {
                    chat.order
                        .iter()
                        .map(|key| RenderEntry::Node {
                            key: key.clone(),
                            group_part: None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };

        let mut included = HashSet::new();
        let mut entry_anchors = Vec::new();
        for entry in &entries {
            let members: Vec<(String, Option<String>)> = match entry {
                RenderEntry::Node { key, group_part } => {
                    vec![(key.clone(), group_part.clone())]
                }
                RenderEntry::Group { key } => grouped
                    .as_ref()
                    .map(|grouped| grouped.group_source(key).get())
                    .and_then(|group| group)
                    .map(|group| {
                        group
                            .members
                            .iter()
                            .map(|member| (member.key.clone(), member.group_part.clone()))
                            .collect()
                    })
                    .unwrap_or_default(),
            };
            let mut anchor = None;
            for (key, _) in members {
                included.insert(key.clone());
                if let Some(node) = chat.as_ref().and_then(|chat| chat.nodes.get(&key)) {
                    anchor =
                        Some(anchor.map_or(node.anchor_seq, |old: u64| old.min(node.anchor_seq)));
                }
            }
            entry_anchors.push(anchor);
        }

        let mut unlisted: Vec<_> = nodes
            .iter()
            .filter(|node| !included.contains(&node.key))
            .cloned()
            .collect();
        unlisted.sort_by(|left, right| {
            left.anchor_seq
                .cmp(&right.anchor_seq)
                .then_with(|| left.key.cmp(&right.key))
        });
        let mut next_unlisted = 0;
        for (index, entry) in entries.iter().enumerate() {
            if let Some(anchor) = entry_anchors[index] {
                while let Some(node) = unlisted.get(next_unlisted) {
                    if node.anchor_seq > anchor {
                        break;
                    }
                    self.append_node(
                        &chat,
                        &mut new_sources,
                        &mut rows,
                        &mut targets,
                        &node.key,
                        None,
                        None,
                    );
                    next_unlisted += 1;
                }
            }
            match entry {
                RenderEntry::Node { key, group_part } => {
                    self.append_node(
                        &chat,
                        &mut new_sources,
                        &mut rows,
                        &mut targets,
                        key,
                        group_part.clone(),
                        None,
                    );
                }
                RenderEntry::Group { key: group_key } => {
                    active_groups.insert(group_key.clone());
                    let row_key = format!("group:{group_key}");
                    targets.push((
                        row_key.clone(),
                        InspectorChatTarget {
                            group_key: Some(group_key.clone()),
                            ..InspectorChatTarget::default()
                        },
                    ));
                    rows.push(InspectorRow {
                        key: row_key.clone(),
                        parent: None,
                        depth: 0,
                        disclosure: None,
                    });
                    let Some(grouped_view) = grouped.clone() else {
                        continue;
                    };
                    let source_value = grouped_view.group_source(group_key);
                    let group = source_value.get();
                    if !new_sources.contains_key(&row_key) {
                        if let Some(existing) = self
                            .inner
                            .lock()
                            .expect("chat model poisoned")
                            .sources
                            .get(&row_key)
                            .cloned()
                        {
                            new_sources.insert(row_key.clone(), existing);
                        } else {
                            let object = group.as_ref().map(|group| group.object.clone());
                            let record_source = InspectorRecordSource::new(
                                group.as_deref().map(group_record),
                                object,
                            );
                            let weak_record = Arc::downgrade(&record_source);
                            let source_for_rows = source_value.clone();
                            let subscription = source_value.subscribe(move || {
                                let Some(record_source) = weak_record.upgrade() else {
                                    return;
                                };
                                let current = source_for_rows.get();
                                record_source.set(
                                    current.as_deref().map(group_record),
                                    current.as_ref().map(|group| group.object.clone()),
                                );
                            });
                            record_source.keep(subscription);
                            new_sources.insert(row_key.clone(), record_source);
                        }
                    }
                    if let Some(group) = group {
                        for member in group.members.iter() {
                            self.append_node(
                                &chat,
                                &mut new_sources,
                                &mut rows,
                                &mut targets,
                                &member.key,
                                member.group_part.clone(),
                                Some(row_key.clone()),
                            );
                        }
                    }
                    let subscribers = self.inner.lock().expect("chat model poisoned").subscribers;
                    let already = self
                        .inner
                        .lock()
                        .expect("chat model poisoned")
                        .group_stops
                        .contains_key(group_key);
                    if subscribers > 0 && !already {
                        let source_for_membership = grouped_view.group_source(group_key);
                        let members = Mutex::new(
                            source_for_membership
                                .get()
                                .map(|group| group.members.clone()),
                        );
                        let weak_model = Arc::downgrade(self);
                        let membership_source = source_for_membership.clone();
                        let stop = source_for_membership.subscribe(move || {
                            let next = membership_source.get().map(|group| group.members.clone());
                            let mut members =
                                members.lock().expect("group member comparison poisoned");
                            let same_members = match (&next, &*members) {
                                (None, None) => true,
                                (Some(next), Some(previous)) => Arc::ptr_eq(next, previous),
                                _ => false,
                            };
                            if same_members {
                                return;
                            }
                            *members = next;
                            drop(members);
                            if let Some(model) = weak_model.upgrade() {
                                model.schedule();
                            }
                        });
                        keepalive.push((group_key.clone(), Box::new(stop)));
                    }
                }
            }
        }
        while let Some(node) = unlisted.get(next_unlisted) {
            self.append_node(
                &chat,
                &mut new_sources,
                &mut rows,
                &mut targets,
                &node.key,
                None,
                None,
            );
            next_unlisted += 1;
        }

        let row_keys: HashSet<String> = rows.iter().map(|row| row.key.clone()).collect();
        let rows_store;
        {
            let mut inner = self.inner.lock().expect("chat model poisoned");
            inner.order = chat.as_ref().map(|chat| chat.order.clone());
            inner.entries = entries_arc;
            inner.keys = keys;
            inner.anchors = anchors;
            let grouped_changed = match (&inner.grouped, &grouped) {
                (None, None) => false,
                (Some(old), Some(next)) => !old.same_view(next),
                _ => true,
            };
            if grouped_changed {
                inner.group_stops.clear();
                inner.sources.clear();
            }
            inner.grouped = grouped;
            let store_changed = match (&inner.node_store, chat.as_ref().map(|chat| &chat.nodes)) {
                (None, None) => false,
                (Some(old), Some(next)) => !old.same_store(next),
                _ => true,
            };
            if store_changed {
                inner.sources.clear();
            }
            inner.node_store = chat.as_ref().map(|chat| chat.nodes.clone());
            inner
                .group_stops
                .retain(|key, _| active_groups.contains(key));
            for (key, subscription) in keepalive {
                if !inner.group_stops.contains_key(&key) {
                    if let Ok(subscription) = subscription.downcast::<ObservableSubscription>() {
                        inner.group_stops.insert(key, *subscription);
                    }
                }
            }
            inner.sources = new_sources
                .into_iter()
                .filter(|(key, _)| row_keys.contains(key))
                .collect();
            inner.targets = targets;
            rows_store = inner.rows.clone();
        }
        rows_store.set(rows);
    }
}

/// RAII structural subscription.
pub struct ChatNodeModelSubscription {
    model: Arc<ChatNodeModel>,
    _row_subscription: ObservableSubscription,
}

impl Drop for ChatNodeModelSubscription {
    fn drop(&mut self) {
        self.model.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u068c::chat_types::{
        ChatNode, ChatNodeStore, ChatTimeline, ChatVisibility, ConversationLocation,
        ConversationSnapshot, DataObject, GroupSnapshot, NodeReference, ObjectHandle, RenderEntry,
    };
    use std::sync::RwLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TestBinding {
        snapshot: RwLock<ConversationSnapshot>,
        listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
        activations: AtomicUsize,
    }

    impl TestBinding {
        fn new(snapshot: ConversationSnapshot) -> Arc<Self> {
            Arc::new(Self {
                snapshot: RwLock::new(snapshot),
                listeners: Mutex::new(Vec::new()),
                activations: AtomicUsize::new(0),
            })
        }
    }

    impl ConversationBindingFacade for TestBinding {
        fn snapshot(&self) -> ConversationSnapshot {
            self.snapshot.read().expect("snapshot").clone()
        }
        fn activate(&self, target: &str) {
            assert_eq!(target, "chat");
            self.activations.fetch_add(1, Ordering::SeqCst);
        }
        fn subscribe_snapshot(
            &self,
            listener: Box<dyn Fn() + Send + Sync>,
        ) -> Box<dyn Fn() + Send + Sync> {
            self.listeners
                .lock()
                .expect("listeners")
                .push(Arc::from(listener));
            Box::new(|| {})
        }
    }

    fn node(key: &str, anchor: u64) -> Arc<ChatNode> {
        Arc::new(ChatNode {
            object: ObjectHandle::new(),
            key: key.into(),
            kind: "test".into(),
            id: key.into(),
            target: "chat".into(),
            anchor_seq: anchor,
            location: ConversationLocation::Session,
            visibility: ChatVisibility::Visible,
            data: DataObject::object(serde_json::json!({"text": key})),
        })
    }

    fn snapshot(
        store: &ChatNodeStore,
        order: Vec<String>,
        grouped: Option<ConversationGroupedView>,
    ) -> ConversationSnapshot {
        ConversationSnapshot {
            chat: Some(ChatSnapshot::new(
                order,
                store.clone(),
                ChatTimeline::default(),
            )),
            grouped,
        }
    }

    fn row_keys(model: &Arc<ChatNodeModel>) -> Vec<String> {
        model
            .get_snapshot()
            .iter()
            .map(|row| row.key.clone())
            .collect()
    }

    fn member(key: &str, part: Option<&str>) -> Arc<NodeReference> {
        Arc::new(NodeReference {
            object: ObjectHandle::new(),
            key: key.into(),
            group_part: part.map(str::to_owned),
        })
    }

    fn node_with_visibility(key: &str, anchor: u64, visibility: ChatVisibility) -> Arc<ChatNode> {
        Arc::new(ChatNode {
            object: ObjectHandle::new(),
            key: key.into(),
            kind: "test".into(),
            id: key.into(),
            target: "chat".into(),
            anchor_seq: anchor,
            location: ConversationLocation::Session,
            visibility,
            data: DataObject::object(serde_json::json!({"text": key})),
        })
    }

    #[test]
    fn nests_group_members_and_keeps_hidden_unlisted_nodes() {
        let store = ChatNodeStore::default();
        store.replace(vec![
            node_with_visibility("first", 1, ChatVisibility::Visible),
            node_with_visibility("second", 2, ChatVisibility::Visible),
            node_with_visibility("hidden", 3, ChatVisibility::Hidden),
        ]);
        let grouped = ConversationGroupedView::new(vec![
            RenderEntry::Group {
                key: "group".into(),
            },
            RenderEntry::Node {
                key: "second".into(),
                group_part: None,
            },
        ]);
        grouped.set_group(Arc::new(GroupSnapshot {
            object: ObjectHandle::new(),
            key: "group".into(),
            data: DataObject::object(serde_json::json!({"name": "group"})),
            members: Arc::new(vec![member("first", Some("part"))]),
        }));
        let binding = TestBinding::new(snapshot(&store, vec![], Some(grouped)));
        let model = ChatNodeModel::new(binding);
        assert_eq!(
            row_keys(&model),
            vec![
                "group:group",
                "node:first:part",
                "node:second:",
                "node:hidden:"
            ]
        );
        let row = model
            .get_snapshot()
            .into_iter()
            .find(|row| row.key == "node:first:part")
            .expect("first row");
        assert_eq!(row.parent.as_deref(), Some("group:group"));
        assert_eq!(row.depth, 1);
    }

    #[test]
    fn inserts_unlisted_nodes_before_anchor_positions_and_end() {
        let store = ChatNodeStore::default();
        store.replace(vec![
            node("missing-1", 1),
            node("present-1", 2),
            node("missing-2", 3),
            node("present-2", 4),
            node("missing-3", 5),
        ]);
        let grouped = ConversationGroupedView::new(vec![
            RenderEntry::Node {
                key: "present-1".into(),
                group_part: None,
            },
            RenderEntry::Node {
                key: "present-2".into(),
                group_part: None,
            },
        ]);
        let binding = TestBinding::new(snapshot(&store, vec![], Some(grouped)));
        let model = ChatNodeModel::new(binding);
        assert_eq!(
            row_keys(&model),
            vec![
                "node:missing-1:",
                "node:present-1:",
                "node:missing-2:",
                "node:present-2:",
                "node:missing-3:",
            ]
        );
    }

    #[test]
    fn publishes_content_updates_without_reordering_rows() {
        let store = ChatNodeStore::default();
        let first = node("first", 1);
        let second = node("second", 2);
        store.replace(vec![first.clone(), second]);
        let binding = TestBinding::new(snapshot(
            &store,
            vec!["first".into(), "second".into()],
            None,
        ));
        let model = ChatNodeModel::new(binding);
        assert_eq!(row_keys(&model), vec!["node:first:", "node:second:"]);
        let updated = Arc::new(ChatNode {
            object: first.object.clone(),
            key: first.key.clone(),
            kind: first.kind.clone(),
            id: first.id.clone(),
            target: first.target.clone(),
            anchor_seq: first.anchor_seq,
            location: first.location.clone(),
            visibility: first.visibility,
            data: DataObject::object(serde_json::json!({"text": "updated"})),
        });
        store.upsert(vec![updated.clone()]);
        model.refresh(false);
        assert_eq!(row_keys(&model), vec!["node:first:", "node:second:"]);
        assert_eq!(
            model
                .row("node:first:")
                .and_then(|row| row.get_snapshot())
                .map(|record| record.value["data"]["text"].as_str().unwrap().to_owned()),
            Some("updated".into())
        );
    }
    #[test]
    fn group_membership_identity_controls_structural_invalidation() {
        let store = ChatNodeStore::default();
        store.replace(vec![node("first", 1)]);
        let grouped = ConversationGroupedView::new(vec![RenderEntry::Group {
            key: "group".into(),
        }]);
        let members = Arc::new(vec![member("first", None)]);
        let make_group = |members: Arc<Vec<Arc<NodeReference>>>| {
            Arc::new(GroupSnapshot {
                object: ObjectHandle::new(),
                key: "group".into(),
                data: DataObject::object(serde_json::json!({"name": "group"})),
                members,
            })
        };
        grouped.set_group(make_group(members.clone()));
        let binding = TestBinding::new(snapshot(&store, vec![], Some(grouped.clone())));
        let model = ChatNodeModel::new(binding);
        let _subscription = model.subscribe(|| {});
        grouped.set_group(make_group(members));
        assert!(!model.inner.lock().expect("chat model poisoned").queued);
        grouped.set_group(make_group(Arc::new(vec![member("first", None)])));
        assert!(model.inner.lock().expect("chat model poisoned").queued);
        model.flush_scheduled();
        assert!(!model.inner.lock().expect("chat model poisoned").queued);
    }
}
