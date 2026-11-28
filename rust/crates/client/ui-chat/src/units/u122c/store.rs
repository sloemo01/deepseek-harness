//! Keyed Chat node store with observable per-key sources.
//!
//! Exact port of the store machinery in
//! `conversation-nodes/chat-snapshot-builder.ts` (`MutableChatSource`,
//! `TurnKindNodes`, `MutableChatNodeStore`, `MutableChatLocationIndex`).
//!
//! The TypeScript publication contract is identity-based: a source notifies
//! only when its snapshot value changes identity. Values here are immutable
//! and compared structurally, the conservative native equivalent: subscribers
//! are notified exactly when the published value's content changes.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use super::model::{ChatConversationViewNode, ChatGroupTree};
use super::process::{ChatTurnProcessPresentation, ChatTurnProcessProjector};
use super::segments::GroupTreeSegments;

/// Read-only node lookup shared by the derivation projections.
pub trait NodeLookup {
    /// Current Node for one stable key.
    fn get(&self, key: &str) -> Option<&ChatConversationViewNode>;
}

type Listener = Rc<dyn Fn()>;

/// Shared listener registry with id-keyed removal.
pub(crate) struct SharedListeners {
    inner: Rc<RefCell<Vec<(u64, Listener)>>>,
    next_id: Cell<u64>,
}

impl Default for SharedListeners {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for SharedListeners {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            next_id: self.next_id.clone(),
        }
    }
}

impl SharedListeners {
    pub(crate) fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(Vec::new())),
            next_id: Cell::new(0),
        }
    }

    pub(crate) fn subscribe(&self, listener: Listener) -> Box<dyn Fn()> {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.inner.borrow_mut().push((id, listener));
        let inner = Rc::downgrade(&self.inner);
        Box::new(move || {
            if let Some(inner) = inner.upgrade() {
                inner.borrow_mut().retain(|(candidate, _)| *candidate != id);
            }
        })
    }

    /// `notifySubscribers`: iterate a snapshot of the listener set so a
    /// listener unsubscribing itself or others cannot corrupt iteration.
    pub(crate) fn notify(&self) {
        let listeners: Vec<Listener> = self
            .inner
            .borrow()
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect();
        for listener in listeners {
            listener();
        }
    }
}

/// One keyed observable whose published snapshot notifies on change
/// (`MutableChatSource`).
pub(crate) struct MutableChatSource<T: Clone + PartialEq> {
    published: RefCell<T>,
    pub(crate) listeners: SharedListeners,
}

impl<T: Clone + PartialEq> MutableChatSource<T> {
    fn new(initial: T) -> Self {
        Self {
            published: RefCell::new(initial),
            listeners: SharedListeners::new(),
        }
    }

    /// Republish when the current value differs from the notified one.
    fn publish(&self, next: T) {
        let changed = *self.published.borrow() != next;
        if changed {
            *self.published.borrow_mut() = next;
            self.listeners.notify();
        }
    }
}

/// Per-key observable node source (`ChatNodeSource`).
pub struct ChatNodeSource {
    pub(crate) source: Rc<MutableChatSource<Option<ChatConversationViewNode>>>,
}

impl ChatNodeSource {
    /// Current Node for this source's stable key.
    pub fn get_snapshot(&self) -> Option<ChatConversationViewNode> {
        self.source.published.borrow().clone()
    }

    /// Subscribe to changes of this key; call the returned closure to unsubscribe.
    pub fn subscribe(&self, listener: impl Fn() + 'static) -> Box<dyn Fn()> {
        self.source.listeners.subscribe(Rc::new(listener))
    }
}

/// Per-key observable for the Turn-process presentation surrounding one Node.
pub struct ChatNodeProcessSource {
    pub(crate) source: Rc<MutableChatSource<Option<ChatTurnProcessPresentation>>>,
}

impl ChatNodeProcessSource {
    pub fn get_snapshot(&self) -> Option<ChatTurnProcessPresentation> {
        self.source.published.borrow().clone()
    }

    pub fn subscribe(&self, listener: impl Fn() + 'static) -> Box<dyn Fn()> {
        self.source.listeners.subscribe(Rc::new(listener))
    }
}

/// Observable boolean source (`bottomSource`).
pub struct ChatBoolSource {
    pub(crate) source: Rc<MutableChatSource<bool>>,
}

impl ChatBoolSource {
    pub fn get_snapshot(&self) -> bool {
        *self.source.published.borrow()
    }

    pub fn subscribe(&self, listener: impl Fn() + 'static) -> Box<dyn Fn()> {
        self.source.listeners.subscribe(Rc::new(listener))
    }
}

/// Observable per-(turn, kind) data source (`turnDataSource`).
pub struct ChatTurnDataSource {
    pub(crate) source: Rc<MutableChatSource<Vec<dsh_prelude::serde_json::Value>>>,
}

impl ChatTurnDataSource {
    pub fn get_snapshot(&self) -> Vec<dsh_prelude::serde_json::Value> {
        self.source.published.borrow().clone()
    }

    pub fn subscribe(&self, listener: impl Fn() + 'static) -> Box<dyn Fn()> {
        self.source.listeners.subscribe(Rc::new(listener))
    }
}

/// Membership is indexed on write; ordered arrays are materialized only for
/// observed collections (`TurnKindNodes`).
pub(crate) struct TurnKindNodes {
    nodes: Vec<(String, ChatConversationViewNode)>,
    dirty: Cell<bool>,
    current: RefCell<Vec<dsh_prelude::serde_json::Value>>,
    observable: Option<Rc<MutableChatSource<Vec<dsh_prelude::serde_json::Value>>>>,
}

impl Default for TurnKindNodes {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            dirty: Cell::new(false),
            current: RefCell::new(Vec::new()),
            observable: None,
        }
    }
}

impl TurnKindNodes {
    fn source(&mut self) -> Rc<MutableChatSource<Vec<dsh_prelude::serde_json::Value>>> {
        if self.observable.is_none() {
            let initial = self.read();
            self.observable = Some(Rc::new(MutableChatSource::new(initial)));
        }
        self.observable.as_ref().expect("initialized above").clone()
    }

    fn set(&mut self, node: &ChatConversationViewNode) {
        let unchanged = self
            .nodes
            .iter()
            .find(|(key, _)| key == &node.key)
            .is_some_and(|(_, existing)| {
                existing.data == node.data && existing.anchor_seq == node.anchor_seq
            });
        match self.nodes.iter().position(|(key, _)| key == &node.key) {
            Some(position) => self.nodes[position] = (node.key.clone(), node.clone()),
            None => self.nodes.push((node.key.clone(), node.clone())),
        }
        if !unchanged {
            self.dirty.set(true);
        }
    }

    fn delete(&mut self, key: &str) {
        self.nodes.retain(|(candidate, _)| candidate != key);
        self.dirty.set(true);
    }

    fn publish(&mut self) {
        if let Some(observable) = &self.observable {
            let next = self.read();
            observable.publish(next);
        }
    }

    fn read(&self) -> Vec<dsh_prelude::serde_json::Value> {
        if self.dirty.get() {
            let mut ordered: Vec<&ChatConversationViewNode> =
                self.nodes.iter().map(|(_, node)| node).collect();
            ordered.sort_by(|left, right| {
                left.anchor_seq
                    .partial_cmp(&right.anchor_seq)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            *self.current.borrow_mut() =
                ordered.into_iter().map(|node| node.data.clone()).collect();
            self.dirty.set(false);
        }
        self.current.borrow().clone()
    }
}

/// Stable live keyed reader for Chat nodes (`MutableChatNodeStore`).
pub struct ChatNodeStore {
    by_key: HashMap<String, ChatConversationViewNode>,
    insertion_order: Vec<String>,
    turn_processes: ChatTurnProcessProjector,
    sources: HashMap<String, Rc<MutableChatSource<Option<ChatConversationViewNode>>>>,
    process_sources: HashMap<String, Rc<MutableChatSource<Option<ChatTurnProcessPresentation>>>>,
    bottom_sources: HashMap<String, Rc<MutableChatSource<bool>>>,
    /// Bottom membership: the latest loaded exchange.
    exchanges: GroupTreeSegments,
    dirty_keys: BTreeSet<String>,
    dirty_bottom_keys: BTreeSet<String>,
    dirty_process_keys: BTreeSet<String>,
    turn_kinds: BTreeMap<u32, BTreeMap<String, TurnKindNodes>>,
    dirty_turn_kinds: BTreeSet<(u32, String)>,
    values_dirty: bool,
    values_cache: Vec<ChatConversationViewNode>,
}

impl Default for ChatNodeStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Borrowed read-only lookup over the store's nodes.
pub struct StoreLookup<'a> {
    pub(crate) by_key: &'a HashMap<String, ChatConversationViewNode>,
}

impl NodeLookup for StoreLookup<'_> {
    fn get(&self, key: &str) -> Option<&ChatConversationViewNode> {
        self.by_key.get(key)
    }
}

impl NodeLookup for ChatNodeStore {
    fn get(&self, key: &str) -> Option<&ChatConversationViewNode> {
        self.by_key.get(key)
    }
}

impl ChatNodeStore {
    pub fn new() -> Self {
        Self {
            by_key: HashMap::new(),
            insertion_order: Vec::new(),
            turn_processes: ChatTurnProcessProjector::new(),
            sources: HashMap::new(),
            process_sources: HashMap::new(),
            bottom_sources: HashMap::new(),
            exchanges: GroupTreeSegments::new(ChatGroupTree::Exchange),
            dirty_keys: BTreeSet::new(),
            dirty_bottom_keys: BTreeSet::new(),
            dirty_process_keys: BTreeSet::new(),
            turn_kinds: BTreeMap::new(),
            dirty_turn_kinds: BTreeSet::new(),
            values_dirty: false,
            values_cache: Vec::new(),
        }
    }

    /// Borrowed lookup facade for the derivation projections.
    pub fn lookup(&self) -> StoreLookup<'_> {
        StoreLookup {
            by_key: &self.by_key,
        }
    }

    /// Current Node for one stable key, when visible or hidden.
    pub fn get(&self, key: &str) -> Option<&ChatConversationViewNode> {
        self.by_key.get(key)
    }

    /// Identity-stable observable source for one key.
    pub fn source(&mut self, key: &str) -> ChatNodeSource {
        let initial = self.by_key.get(key).cloned();
        let source = self
            .sources
            .entry(key.to_string())
            .or_insert_with(|| Rc::new(MutableChatSource::new(initial)))
            .clone();
        ChatNodeSource { source }
    }

    /// Whether the visible Node belongs to the latest loaded exchange.
    pub fn bottom_source(&mut self, key: &str) -> ChatBoolSource {
        let initial = self.bottom_membership(key);
        let source = self
            .bottom_sources
            .entry(key.to_string())
            .or_insert_with(|| Rc::new(MutableChatSource::new(initial)))
            .clone();
        ChatBoolSource { source }
    }

    fn bottom_membership(&self, key: &str) -> bool {
        match self.by_key.get(key) {
            Some(node) => {
                node.is_visible_chat_node()
                    && self.exchanges.in_latest(node.location.coordinates().0)
            }
            None => false,
        }
    }

    /// Settle the latest exchange for the loaded Turns and mark the Nodes of
    /// Turns that entered or left it.
    pub fn settle_bottom(&mut self, turn_order: &[u32], locations: &MutableChatLocationIndex) {
        for turn in self.exchanges.settle(turn_order) {
            for key in locations.get_turn(turn) {
                self.dirty_bottom_keys.insert(key.clone());
            }
        }
    }

    /// Observe one Turn's data for a single Node kind, including hidden
    /// Nodes, in anchor order.
    pub fn turn_data_source(&mut self, turn: u32, kind: &str) -> ChatTurnDataSource {
        let collection = self.turn_kind(turn, kind);
        ChatTurnDataSource {
            source: collection.source(),
        }
    }

    fn turn_kind(&mut self, turn: u32, kind: &str) -> &mut TurnKindNodes {
        self.turn_kinds
            .entry(turn)
            .or_default()
            .entry(kind.to_string())
            .or_default()
    }

    fn update_turn_kind(
        &mut self,
        previous: Option<&ChatConversationViewNode>,
        next: Option<&ChatConversationViewNode>,
    ) {
        let before = previous.and_then(|node| node.location.coordinates().0);
        let after = next.and_then(|node| node.location.coordinates().0);
        if let (Some(previous), Some(before_turn)) = (previous, before) {
            let kind_changed = match next {
                Some(next) => next.kind != previous.kind,
                None => true,
            };
            if after != Some(before_turn) || kind_changed {
                let key = previous.key.clone();
                let kind = previous.kind.clone();
                self.turn_kind(before_turn, &kind).delete(&key);
                self.dirty_turn_kinds.insert((before_turn, kind));
            }
        }
        if let (Some(next), Some(after_turn)) = (next, after) {
            let kind = next.kind.clone();
            let node = next.clone();
            self.turn_kind(after_turn, &kind).set(&node);
            self.dirty_turn_kinds.insert((after_turn, kind));
        }
    }

    /// Per-key process presentation source.
    pub fn process_source(&mut self, key: &str) -> ChatNodeProcessSource {
        let initial = self.process(key);
        let source = self
            .process_sources
            .entry(key.to_string())
            .or_insert_with(|| Rc::new(MutableChatSource::new(initial)))
            .clone();
        ChatNodeProcessSource { source }
    }

    /// Current process presentation for one key.
    pub fn process(&self, key: &str) -> Option<ChatTurnProcessPresentation> {
        self.turn_processes.get(self.by_key.get(key)).cloned()
    }

    /// All currently materialized Nodes without imposing render order.
    pub fn values(&mut self) -> &[ChatConversationViewNode] {
        if self.values_dirty {
            self.values_cache = self
                .insertion_order
                .iter()
                .filter_map(|key| self.by_key.get(key).cloned())
                .collect();
            self.values_dirty = false;
        }
        &self.values_cache
    }

    /// Full-window replacement (`replace`).
    pub fn replace(&mut self, nodes: &[ChatConversationViewNode]) {
        let mut previous = std::mem::take(&mut self.by_key);
        self.insertion_order.clear();
        let mut removed: Vec<ChatConversationViewNode> = Vec::new();
        for node in nodes {
            let old = previous.remove(&node.key);
            if old.as_ref() != Some(node) {
                self.update_turn_kind(old.as_ref(), Some(node));
                self.exchanges.track(old.as_ref(), Some(node));
                self.dirty_keys.insert(node.key.clone());
                self.dirty_process_keys.insert(node.key.clone());
            }
            self.by_key.insert(node.key.clone(), node.clone());
            self.insertion_order.push(node.key.clone());
        }
        for (_, old) in previous {
            self.update_turn_kind(Some(&old), None);
            self.exchanges.track(Some(&old), None);
            self.dirty_keys.insert(old.key.clone());
            self.dirty_process_keys.insert(old.key.clone());
            removed.push(old);
        }
        drop(removed);
        self.values_cache = self
            .insertion_order
            .iter()
            .filter_map(|key| self.by_key.get(key).cloned())
            .collect();
        self.values_dirty = false;
    }

    /// Incremental upsert (`upsert`).
    pub fn upsert(&mut self, nodes: &[ChatConversationViewNode]) {
        let mut changed = false;
        for node in nodes {
            if self.by_key.get(&node.key) == Some(node) {
                continue;
            }
            let previous = self.by_key.get(&node.key).cloned();
            self.update_turn_kind(previous.as_ref(), Some(node));
            self.exchanges.track(previous.as_ref(), Some(node));
            if !self.by_key.contains_key(&node.key) {
                self.insertion_order.push(node.key.clone());
            }
            self.by_key.insert(node.key.clone(), node.clone());
            self.dirty_keys.insert(node.key.clone());
            self.dirty_process_keys.insert(node.key.clone());
            changed = true;
        }
        if changed {
            self.values_dirty = true;
        }
    }

    /// Mark all nodes of the given turns for process republishing.
    pub fn touch_processes(&mut self, turns: &BTreeSet<u32>, locations: &MutableChatLocationIndex) {
        for turn in turns {
            for key in locations.get_turn(*turn) {
                self.dirty_process_keys.insert(key.clone());
            }
        }
    }

    /// Full process re-derivation (`replaceProcesses`).
    pub fn replace_processes(&mut self, order: &[String], locations: &MutableChatLocationIndex) {
        let lookup = StoreLookup {
            by_key: &self.by_key,
        };
        let changed = self.turn_processes.replace(order, locations, &lookup);
        self.touch_processes(&changed, locations);
    }

    /// Incremental process re-derivation (`updateProcesses`).
    pub fn update_processes(
        &mut self,
        turns: &BTreeSet<u32>,
        locations: &MutableChatLocationIndex,
    ) {
        let lookup = StoreLookup {
            by_key: &self.by_key,
        };
        let changed = self.turn_processes.update(turns, locations, &lookup);
        self.touch_processes(&changed, locations);
    }

    /// Publish all dirty keys/bottoms/processes/turn-kinds (`publish`).
    pub fn publish(&mut self) {
        let dirty: Vec<String> = std::mem::take(&mut self.dirty_keys).into_iter().collect();
        let mut dirty_bottom: BTreeSet<String> = std::mem::take(&mut self.dirty_bottom_keys);
        for key in &dirty {
            dirty_bottom.insert(key.clone());
        }
        let dirty_processes: Vec<String> = std::mem::take(&mut self.dirty_process_keys)
            .into_iter()
            .collect();
        let dirty_turn_kinds: Vec<(u32, String)> = std::mem::take(&mut self.dirty_turn_kinds)
            .into_iter()
            .collect();
        for key in &dirty {
            if let Some(source) = self.sources.get(key) {
                source.publish(self.by_key.get(key).cloned());
            }
        }
        for key in &dirty_bottom {
            if let Some(source) = self.bottom_sources.get(key) {
                source.publish(self.bottom_membership(key));
            }
        }
        for key in &dirty_processes {
            if let Some(source) = self.process_sources.get(key) {
                source.publish(self.process(key));
            }
        }
        for (turn, kind) in dirty_turn_kinds {
            if let Some(collection) = self
                .turn_kinds
                .get_mut(&turn)
                .and_then(|kinds| kinds.get_mut(&kind))
            {
                collection.publish();
            }
        }
    }
}

/// Owning turn and immediate neighbours in visible target order
/// (`GroupNodePosition`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupNodePosition {
    pub turn: Option<u32>,
    pub previous: Option<String>,
    pub next: Option<String>,
}

/// Stable live Location index for Chat nodes (`MutableChatLocationIndex`).
#[derive(Default)]
pub struct MutableChatLocationIndex {
    turns: HashMap<u32, Vec<String>>,
    steps: HashMap<(u32, u32), Vec<String>>,
    positions: HashMap<String, GroupNodePosition>,
}

impl MutableChatLocationIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ordered Chat Node keys in the turn.
    pub fn get_turn(&self, turn: u32) -> &[String] {
        self.turns.get(&turn).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Ordered Chat Node keys in the step.
    pub fn get_step(&self, turn: u32, step: u32) -> &[String] {
        self.steps
            .get(&(turn, step))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Visible-order neighbourhood of one key.
    pub fn get_position(&self, key: &str) -> Option<&GroupNodePosition> {
        self.positions.get(key)
    }

    /// Rebuild the index over the visible order; returns Turns whose position
    /// facts changed (`rebuild`).
    pub fn rebuild(&mut self, order: &[String], store: &impl NodeLookup) -> Vec<u32> {
        let mut turns: HashMap<u32, Vec<String>> = HashMap::new();
        let mut steps: HashMap<(u32, u32), Vec<String>> = HashMap::new();
        let mut positions: HashMap<String, GroupNodePosition> = HashMap::new();
        let mut changed_turns: BTreeSet<u32> = BTreeSet::new();
        for (index, key) in order.iter().enumerate() {
            let Some(node) = store.get(key) else { continue };
            let (turn, step) = node.location.coordinates();
            let previous = self.positions.get(key);
            let position = GroupNodePosition {
                turn,
                previous: index.checked_sub(1).and_then(|i| order.get(i)).cloned(),
                next: order.get(index + 1).cloned(),
            };
            let unchanged = previous == Some(&position);
            positions.insert(
                key.clone(),
                if unchanged {
                    previous.expect("compared equal").clone()
                } else {
                    position.clone()
                },
            );
            if !unchanged {
                if let Some(old_turn) = previous.and_then(|pos| pos.turn) {
                    changed_turns.insert(old_turn);
                }
                if let Some(new_turn) = position.turn {
                    changed_turns.insert(new_turn);
                }
            }
            let Some(turn) = turn else { continue };
            turns.entry(turn).or_default().push(key.clone());
            let Some(step) = step else { continue };
            steps.entry((turn, step)).or_default().push(key.clone());
        }
        for (key, position) in &self.positions {
            if !positions.contains_key(key) {
                if let Some(turn) = position.turn {
                    changed_turns.insert(turn);
                }
            }
        }
        self.positions = positions;
        self.turns = update_index(std::mem::take(&mut self.turns), turns);
        self.steps = update_index(std::mem::take(&mut self.steps), steps);
        changed_turns.into_iter().collect()
    }

    /// Invalidate aggregate readers when member data changes without moving.
    pub fn touch(&mut self, nodes: &[ChatConversationViewNode]) {
        let mut turns = BTreeSet::new();
        let mut steps = BTreeSet::new();
        for node in nodes {
            let (turn, step) = node.location.coordinates();
            let Some(turn) = turn else { continue };
            if !self
                .turns
                .get(&turn)
                .is_some_and(|keys| keys.iter().any(|key| key == &node.key))
            {
                continue;
            }
            turns.insert(turn);
            if let Some(step) = step {
                steps.insert((turn, step));
            }
        }
        for turn in turns {
            if let Some(keys) = self.turns.get(&turn).cloned() {
                self.turns.insert(turn, keys);
            }
        }
        for step in steps {
            if let Some(keys) = self.steps.get(&step).cloned() {
                self.steps.insert(step, keys);
            }
        }
    }
}

/// `updateIndex`: retain key sets whose membership is unchanged so aggregate
/// readers can compare by value.
fn update_index<K: std::hash::Hash + Eq + Clone>(
    previous: HashMap<K, Vec<String>>,
    next_mutable: HashMap<K, Vec<String>>,
) -> HashMap<K, Vec<String>> {
    let mut next = HashMap::new();
    let keys: std::collections::HashSet<K> = previous
        .keys()
        .chain(next_mutable.keys())
        .cloned()
        .collect();
    for key in keys {
        let before = previous.get(&key).cloned().unwrap_or_default();
        let candidate = next_mutable.get(&key).cloned().unwrap_or_default();
        let value = if before == candidate {
            before
        } else {
            candidate.clone()
        };
        if !candidate.is_empty() {
            next.insert(key, value);
        }
    }
    next
}
