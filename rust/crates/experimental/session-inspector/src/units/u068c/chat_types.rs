//! Narrow native Conversation facade consumed by the Session Inspector.
//!
//! The browser implementation indexes JavaScript object identity. Native Rust uses
//! opaque handles whose strong token is owned by the immutable publication itself:
//! keeping the handle keeps exactly that publication's identity alive, while the
//! Inspector's index stores only a weak token and never retains replaced objects.
//! Conversation integration must mint one handle per immutable node/group/location
//! publication and preserve a handle only when the same immutable object is reused.

use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock, Weak};

use super::observable::ObservableValue;

static NEXT_OBJECT: AtomicUsize = AtomicUsize::new(1);

/// Opaque runtime-object identity supplied by the Conversation object layer.
#[derive(Clone, Debug)]
pub struct ObjectHandle {
    id: usize,
    token: Arc<()>,
}

impl ObjectHandle {
    pub fn new() -> Self {
        Self {
            id: NEXT_OBJECT.fetch_add(1, Ordering::Relaxed),
            token: Arc::new(()),
        }
    }

    pub fn id(&self) -> usize {
        self.id
    }

    pub fn weak(&self) -> Weak<()> {
        Arc::downgrade(&self.token)
    }

    pub fn same(&self, other: &Self) -> bool {
        self.id == other.id && Arc::ptr_eq(&self.token, &other.token)
    }

    pub fn matches_weak(&self, weak: &Weak<()>) -> bool {
        weak.upgrade()
            .is_some_and(|token| Arc::ptr_eq(&token, &self.token))
    }
}

impl Default for ObjectHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for ObjectHandle {
    fn eq(&self, other: &Self) -> bool {
        self.same(other)
    }
}
impl Eq for ObjectHandle {}
impl std::hash::Hash for ObjectHandle {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        Arc::as_ptr(&self.token).hash(state);
    }
}

/// JSON value plus the optional runtime identity it has when materialized as an object.
#[derive(Clone, Debug, PartialEq)]
pub struct DataObject {
    pub value: Value,
    pub object: Option<ObjectHandle>,
}

impl DataObject {
    pub fn object(value: Value) -> Self {
        Self {
            value,
            object: Some(ObjectHandle::new()),
        }
    }

    pub fn primitive(value: Value) -> Self {
        Self {
            value,
            object: None,
        }
    }
}

/// Stable reader for Location-owned business values. Values are stored opaquely;
/// Inspector indexing names the store object itself, never arbitrary internal state.
#[derive(Debug)]
pub struct LocationDataStore {
    pub object: ObjectHandle,
    values: RwLock<HashMap<String, DataObject>>,
}

impl LocationDataStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            object: ObjectHandle::new(),
            values: RwLock::new(HashMap::new()),
        })
    }

    pub fn get(&self, key: &str) -> Option<DataObject> {
        self.values
            .read()
            .expect("location data poisoned")
            .get(key)
            .cloned()
    }

    pub fn set(&self, key: impl Into<String>, value: DataObject) {
        self.values
            .write()
            .expect("location data poisoned")
            .insert(key.into(), value);
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LocationStatus {
    Open,
    Closed,
    #[default]
    Unknown,
}

/// Immutable resolved boundary for one Agent turn.
#[derive(Debug)]
pub struct TurnLocation {
    pub object: ObjectHandle,
    pub turn: u64,
    pub status: LocationStatus,
    pub steps: Vec<Arc<StepLocation>>,
    pub data: Arc<LocationDataStore>,
}

impl TurnLocation {
    pub fn new(turn: u64) -> Arc<Self> {
        Arc::new(Self {
            object: ObjectHandle::new(),
            turn,
            status: LocationStatus::Unknown,
            steps: Vec::new(),
            data: LocationDataStore::new(),
        })
    }
}

/// Immutable resolved boundary for one Agent step.
#[derive(Debug)]
pub struct StepLocation {
    pub object: ObjectHandle,
    pub turn: u64,
    pub step: u64,
    pub status: LocationStatus,
    pub data: Arc<LocationDataStore>,
}

impl StepLocation {
    pub fn new(turn: u64, step: u64) -> Arc<Self> {
        Arc::new(Self {
            object: ObjectHandle::new(),
            turn,
            step,
            status: LocationStatus::Unknown,
            data: LocationDataStore::new(),
        })
    }
}

/// Engine-owned placement of one matched event in the Session hierarchy.
#[derive(Clone, Debug)]
pub enum ConversationLocation {
    Session,
    Turn(Arc<TurnLocation>),
    Step {
        turn: Arc<TurnLocation>,
        step: Arc<StepLocation>,
    },
    Unresolved,
}

impl ConversationLocation {
    pub fn coordinates(&self) -> (Option<u64>, Option<u64>) {
        match self {
            Self::Turn(turn) => (Some(turn.turn), None),
            Self::Step { turn, step } => (Some(turn.turn), Some(step.step)),
            Self::Session | Self::Unresolved => (None, None),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Turn(turn) => turn.turn.to_string(),
            Self::Step { turn, step } => format!("{}/{}", turn.turn, step.step),
            Self::Session => "session".to_owned(),
            Self::Unresolved => "unresolved".to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChatVisibility {
    Visible,
    Hidden,
}

/// Final Chat render unit projected by the native conversation lane.
#[derive(Debug)]
pub struct ChatNode {
    pub object: ObjectHandle,
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub anchor_seq: u64,
    pub location: ConversationLocation,
    pub visibility: ChatVisibility,
    pub data: DataObject,
}

impl ChatNode {
    pub fn visible(&self) -> bool {
        self.visibility == ChatVisibility::Visible
    }

    /// Lossless table/detail projection; runtime object handles are never serialized.
    pub fn to_json(&self) -> Value {
        let (turn, step) = self.location.coordinates();
        serde_json::json!({
            "key": self.key,
            "kind": self.kind,
            "id": self.id,
            "target": self.target,
            "anchorSeq": self.anchor_seq,
            "location": {
                "kind": match self.location {
                    ConversationLocation::Session => "session",
                    ConversationLocation::Turn(_) => "turn",
                    ConversationLocation::Step { .. } => "step",
                    ConversationLocation::Unresolved => "unresolved",
                },
                "turn": turn,
                "step": step,
            },
            "visibility": if self.visible() { "visible" } else { "hidden" },
            "data": self.data.value,
        })
    }
}

type KeyListeners = Arc<RwLock<HashMap<usize, Arc<dyn Fn() + Send + Sync>>>>;

#[derive(Default)]
pub(crate) struct ChatNodeStoreInner {
    nodes: HashMap<String, Arc<ChatNode>>,
    insertion: Vec<String>,
    listeners: HashMap<String, KeyListeners>,
    next_listener: usize,
}

/// Stable live per-key reader for Chat nodes.
#[derive(Clone, Default)]
pub struct ChatNodeStore {
    inner: Arc<RwLock<ChatNodeStoreInner>>,
}

impl std::fmt::Debug for ChatNodeStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatNodeStore").finish_non_exhaustive()
    }
}

impl ChatNodeStore {
    pub(crate) fn downgrade(&self) -> Weak<RwLock<ChatNodeStoreInner>> {
        Arc::downgrade(&self.inner)
    }

    pub(crate) fn from_inner(inner: Arc<RwLock<ChatNodeStoreInner>>) -> Self {
        Self { inner }
    }

    pub fn same_store(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub fn get(&self, key: &str) -> Option<Arc<ChatNode>> {
        self.inner
            .read()
            .expect("chat node store poisoned")
            .nodes
            .get(key)
            .cloned()
    }

    /// All currently materialized nodes without imposing render order.
    pub fn values(&self) -> Vec<Arc<ChatNode>> {
        let inner = self.inner.read().expect("chat node store poisoned");
        inner
            .insertion
            .iter()
            .filter_map(|key| inner.nodes.get(key).cloned())
            .collect()
    }

    pub fn replace(&self, nodes: Vec<Arc<ChatNode>>) {
        let mut changed = Vec::new();
        {
            let mut inner = self.inner.write().expect("chat node store poisoned");
            let mut next = HashMap::new();
            let mut insertion = Vec::new();
            for node in nodes {
                if inner
                    .nodes
                    .get(&node.key)
                    .is_none_or(|old| !Arc::ptr_eq(old, &node))
                {
                    changed.push(node.key.clone());
                }
                insertion.push(node.key.clone());
                next.insert(node.key.clone(), node);
            }
            for key in inner.nodes.keys() {
                if !next.contains_key(key) {
                    changed.push(key.clone());
                }
            }
            inner.nodes = next;
            inner.insertion = insertion;
        }
        self.notify_keys(changed);
    }

    pub fn upsert(&self, nodes: Vec<Arc<ChatNode>>) {
        let mut changed = Vec::new();
        {
            let mut inner = self.inner.write().expect("chat node store poisoned");
            for node in nodes {
                if !inner.nodes.contains_key(&node.key) {
                    inner.insertion.push(node.key.clone());
                }
                if inner
                    .nodes
                    .get(&node.key)
                    .is_none_or(|old| !Arc::ptr_eq(old, &node))
                {
                    changed.push(node.key.clone());
                }
                inner.nodes.insert(node.key.clone(), node);
            }
        }
        self.notify_keys(changed);
    }

    fn notify_keys(&self, keys: Vec<String>) {
        let mut callbacks = Vec::new();
        {
            let inner = self.inner.read().expect("chat node store poisoned");
            for key in keys {
                if let Some(listeners) = inner.listeners.get(&key) {
                    callbacks.extend(
                        listeners
                            .read()
                            .expect("chat node listeners poisoned")
                            .values()
                            .cloned(),
                    );
                }
            }
        }
        for callback in callbacks {
            callback();
        }
    }

    /// Subscribe to one key. Notifications occur only when that key's immutable
    /// publication is replaced or removed.
    pub fn subscribe_key(
        &self,
        key: &str,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> ChatNodeSubscription {
        let listeners = {
            let mut inner = self.inner.write().expect("chat node store poisoned");
            inner
                .listeners
                .entry(key.to_owned())
                .or_insert_with(|| Arc::new(RwLock::new(HashMap::new())))
                .clone()
        };
        let id = {
            let mut inner = self.inner.write().expect("chat node store poisoned");
            inner.next_listener += 1;
            inner.next_listener
        };
        listeners
            .write()
            .expect("chat node listeners poisoned")
            .insert(id, Arc::new(listener));
        ChatNodeSubscription { id, listeners }
    }
}

/// RAII key subscription used by `ChatNodeStore`.
pub struct ChatNodeSubscription {
    id: usize,
    listeners: KeyListeners,
}

impl Drop for ChatNodeSubscription {
    fn drop(&mut self) {
        self.listeners
            .write()
            .expect("chat node listeners poisoned")
            .remove(&self.id);
    }
}

impl std::fmt::Debug for ChatNodeSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChatNodeSubscription")
            .finish_non_exhaustive()
    }
}

/// Turn topology published by the Conversation engine.
#[derive(Clone, Debug, Default)]
pub struct ChatTimeline {
    pub turn_order: Vec<u64>,
    pub turns: BTreeMap<u64, Arc<TurnLocation>>,
}

/// Incremental Chat publication with immutable order and stable keyed readers.
#[derive(Clone)]
pub struct ChatSnapshot {
    pub order: Arc<Vec<String>>,
    pub nodes: ChatNodeStore,
    pub timeline: ChatTimeline,
}

impl ChatSnapshot {
    pub fn new(order: Vec<String>, nodes: ChatNodeStore, timeline: ChatTimeline) -> Self {
        Self {
            order: Arc::new(order),
            nodes,
            timeline,
        }
    }

    pub fn turn_keys(&self, turn: u64) -> Vec<String> {
        let mut nodes: Vec<_> = self
            .nodes
            .values()
            .into_iter()
            .filter(|node| node.location.coordinates().0 == Some(turn))
            .collect();
        nodes.sort_by(|left, right| {
            left.anchor_seq
                .cmp(&right.anchor_seq)
                .then_with(|| left.key.cmp(&right.key))
        });
        nodes.into_iter().map(|node| node.key.clone()).collect()
    }

    pub fn step_keys(&self, turn: u64, step: u64) -> Vec<String> {
        let mut nodes: Vec<_> = self
            .nodes
            .values()
            .into_iter()
            .filter(|node| node.location.coordinates() == (Some(turn), Some(step)))
            .collect();
        nodes.sort_by(|left, right| {
            left.anchor_seq
                .cmp(&right.anchor_seq)
                .then_with(|| left.key.cmp(&right.key))
        });
        nodes.into_iter().map(|node| node.key.clone()).collect()
    }
}

/// One whole node or a renderer-owned part of that node.
#[derive(Debug)]
pub struct NodeReference {
    pub object: ObjectHandle,
    pub key: String,
    pub group_part: Option<String>,
}

/// Root-list reference to a separately observed group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderEntry {
    Node {
        key: String,
        group_part: Option<String>,
    },
    Group {
        key: String,
    },
}

/// Immutable group data and ordered non-nested node references.
#[derive(Debug)]
pub struct GroupSnapshot {
    pub object: ObjectHandle,
    pub key: String,
    pub data: DataObject,
    pub members: Arc<Vec<Arc<NodeReference>>>,
}

type GroupValue = ObservableValue<Option<Arc<GroupSnapshot>>>;

struct GroupedViewInner {
    entries: RwLock<Arc<Vec<RenderEntry>>>,
    groups: RwLock<HashMap<String, Arc<GroupValue>>>,
}

/// Target-local grouped view facade. Its identity follows the grouped view object;
/// its entries array identity follows the currently published immutable root list.
#[derive(Clone)]
pub struct ConversationGroupedView {
    inner: Arc<GroupedViewInner>,
}

impl ConversationGroupedView {
    pub fn new(entries: Vec<RenderEntry>) -> Self {
        Self {
            inner: Arc::new(GroupedViewInner {
                entries: RwLock::new(Arc::new(entries)),
                groups: RwLock::new(HashMap::new()),
            }),
        }
    }

    pub fn same_view(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub fn entries(&self) -> Arc<Vec<RenderEntry>> {
        self.inner
            .entries
            .read()
            .expect("group entries poisoned")
            .clone()
    }

    pub fn same_entries(&self, entries: &Arc<Vec<RenderEntry>>) -> bool {
        Arc::ptr_eq(&self.entries(), entries)
    }

    pub fn set_entries(&self, entries: Vec<RenderEntry>) {
        *self.inner.entries.write().expect("group entries poisoned") = Arc::new(entries);
    }

    pub fn group_source(&self, key: &str) -> Arc<GroupValue> {
        let mut groups = self.inner.groups.write().expect("group sources poisoned");
        groups
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(ObservableValue::new(None)))
            .clone()
    }

    pub fn set_group(&self, group: Arc<GroupSnapshot>) {
        self.group_source(&group.key).set(Some(group));
    }

    pub fn remove_group(&self, key: &str) {
        self.group_source(key).set(None);
    }
}

/// Snapshot face consumed by the Inspector; active target bookkeeping remains in
/// the Conversation owner and is represented by whether a Chat snapshot exists.
#[derive(Clone, Default)]
pub struct ConversationSnapshot {
    pub chat: Option<ChatSnapshot>,
    pub grouped: Option<ConversationGroupedView>,
}

/// Cross-lane Conversation binding facade. The owner supplies current immutable
/// snapshots, activation, and synchronous invalidation; the Inspector never mutates it.
pub trait ConversationBindingFacade: Send + Sync {
    fn snapshot(&self) -> ConversationSnapshot;
    fn activate(&self, target: &str);
    fn subscribe_snapshot(
        &self,
        listener: Box<dyn Fn() + Send + Sync>,
    ) -> Box<dyn Fn() + Send + Sync>;
}
