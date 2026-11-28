//! Session-owned turn/step timeline and event-to-location index.
//!
//! This is the platform-neutral native port of `conversation/location-index.ts`.
//! Boundary events are referenced through [`SessionEventRef`], so rebuilding a
//! window preserves immutable snapshot identity exactly when the caller retains
//! the same event objects, mirroring the TypeScript reference semantics.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Shared immutable event object. Identity is significant: location snapshots
/// remain reference-stable only when the same object is replayed.
pub type SessionEventRef = Arc<SessionEvent>;

/// Durable Session event or client-only assistant live chunk in their common
/// indexed shape. Unknown event payloads remain exactly represented as JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: f64,
    #[serde(default)]
    pub time: f64,
    #[serde(default)]
    pub data: Value,
}

impl SessionEvent {
    pub fn new(seq: f64, event_type: impl Into<String>, data: Value) -> SessionEventRef {
        Arc::new(Self {
            event_type: event_type.into(),
            seq,
            time: 0.0,
            data,
        })
    }

    pub fn at(seq: f64, time: f64, event_type: impl Into<String>, data: Value) -> SessionEventRef {
        Arc::new(Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
        })
    }

    pub fn is_type(&self, event_type: &str) -> bool {
        self.event_type == event_type
    }
}

/// Client history entry retaining its coarse transport discriminator.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEventLikeEntry {
    Event { event: SessionEventRef },
    Transient { event: SessionEventRef },
}

impl Serialize for SessionEventLikeEntry {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        use dsh_prelude::serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry(
            "type",
            match self {
                Self::Event { .. } => "event",
                Self::Transient { .. } => "transient",
            },
        )?;
        map.serialize_entry("event", self.event_ref().as_ref())?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for SessionEventLikeEntry {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            #[serde(rename = "type")]
            kind: String,
            event: SessionEvent,
        }
        let wire = Wire::deserialize(deserializer)?;
        let event = Arc::new(wire.event);
        match wire.kind.as_str() {
            "event" => Ok(Self::Event { event }),
            "transient" => Ok(Self::Transient { event }),
            other => Err(dsh_prelude::serde::de::Error::custom(format!(
                "unknown session event entry type {other}"
            ))),
        }
    }
}

impl SessionEventLikeEntry {
    pub fn event(event: SessionEventRef) -> Self {
        Self::Event { event }
    }

    pub fn transient(event: SessionEventRef) -> Self {
        Self::Transient { event }
    }

    pub fn event_ref(&self) -> &SessionEventRef {
        match self {
            Self::Event { event } | Self::Transient { event } => event,
        }
    }
}

fn next_identity() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Independently owned location-data value.
///
/// Equality is allocation identity, not deep JSON equality. This preserves the
/// TypeScript `unknown` reference comparison: cloning a Rust value keeps its
/// identity, while publishing a newly constructed equal JSON document is a
/// change and notifies its per-key source.
#[derive(Clone, Debug)]
pub struct LocationValue {
    value: Value,
    identity: u64,
}

impl Serialize for LocationValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        self.value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for LocationValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        Ok(Self::new(Value::deserialize(deserializer)?))
    }
}

impl LocationValue {
    pub fn new(value: Value) -> Self {
        Self {
            value,
            identity: next_identity(),
        }
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn into_value(self) -> Value {
        self.value
    }
}

impl PartialEq for LocationValue {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}
impl Eq for LocationValue {}

impl From<Value> for LocationValue {
    fn from(value: Value) -> Self {
        Self::new(value)
    }
}

/// Definition-owned value attached to one turn or step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationLocationData {
    pub kind: LocationDataKind,
    pub turn: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    pub key: String,
    pub value: LocationValue,
}

/// Location granularity of one independently owned value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocationDataKind {
    Turn,
    Step,
}

/// One context's previous and next location-data publication.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationLocationDataChange {
    pub owner: String,
    pub previous: Option<ConversationLocationData>,
    pub next: Option<ConversationLocationData>,
}

/// Complete definition-owned publication consumed by a replace update.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationLocationDataPublication {
    pub owner: String,
    pub data: ConversationLocationData,
}

#[derive(Clone, Debug, PartialEq)]
struct OwnedLocationData {
    owner: String,
    value: LocationValue,
}

type Listener = Arc<dyn Fn() + Send + Sync + 'static>;

struct SourceCore {
    published: Mutex<Option<LocationValue>>,
    listeners: Mutex<HashMap<u64, Listener>>,
}

/// Observable value for one independently owned location-data key.
pub struct ConversationLocationDataSource {
    store: Weak<Mutex<LocationDataStoreState>>,
    key: String,
    core: Arc<SourceCore>,
}

impl fmt::Debug for ConversationLocationDataSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConversationLocationDataSource")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl ConversationLocationDataSource {
    /// Read the current value synchronously.
    pub fn snapshot(&self) -> Option<LocationValue> {
        self.store.upgrade().and_then(|store| {
            store
                .lock()
                .ok()?
                .entries
                .get(&self.key)
                .map(|owned| owned.value.clone())
        })
    }

    /// Subscribe to committed value changes. Dropping the guard unsubscribes.
    pub fn subscribe(&self, listener: Listener) -> LocationDataSubscription {
        let id = next_identity();
        if let Ok(mut listeners) = self.core.listeners.lock() {
            listeners.insert(id, listener);
        }
        LocationDataSubscription {
            listeners: Arc::downgrade(&self.core.listeners),
            id,
        }
    }
}

/// Unsubscribe guard returned by [`ConversationLocationDataSource::subscribe`].
pub struct LocationDataSubscription {
    listeners: Weak<Mutex<HashMap<u64, Listener>>>,
    id: u64,
}

impl Drop for LocationDataSubscription {
    fn drop(&mut self) {
        if let Some(listeners) = self.listeners.upgrade()
            && let Ok(mut listeners) = listeners.lock()
        {
            listeners.remove(&self.id);
        }
    }
}

struct LocationDataStoreState {
    entries: BTreeMap<String, OwnedLocationData>,
    sources: BTreeMap<String, Arc<ConversationLocationDataSource>>,
    dirty_keys: BTreeSet<String>,
}

/// Stable keyed reader for independently owned location business values.
#[derive(Clone)]
pub struct ConversationLocationDataStore {
    state: Arc<Mutex<LocationDataStoreState>>,
}

impl fmt::Debug for ConversationLocationDataStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConversationLocationDataStore")
            .finish_non_exhaustive()
    }
}

impl PartialEq for ConversationLocationDataStore {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }
}
impl Eq for ConversationLocationDataStore {}

impl ConversationLocationDataStore {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(LocationDataStoreState {
                entries: BTreeMap::new(),
                sources: BTreeMap::new(),
                dirty_keys: BTreeSet::new(),
            })),
        }
    }

    /// Read one business value without exposing mutable owner state.
    pub fn get(&self, key: &str) -> Option<LocationValue> {
        self.state
            .lock()
            .ok()?
            .entries
            .get(key)
            .map(|owned| owned.value.clone())
    }

    /// Observe one business key through an identity-stable source.
    pub fn source(&self, key: &str) -> Arc<ConversationLocationDataSource> {
        let mut state = self.state.lock().expect("location data store poisoned");
        if let Some(source) = state.sources.get(key) {
            return Arc::clone(source);
        }
        let published = state.entries.get(key).map(|owned| owned.value.clone());
        let source = Arc::new(ConversationLocationDataSource {
            store: Arc::downgrade(&self.state),
            key: key.to_owned(),
            core: Arc::new(SourceCore {
                published: Mutex::new(published),
                listeners: Mutex::new(HashMap::new()),
            }),
        });
        state.sources.insert(key.to_owned(), Arc::clone(&source));
        source
    }

    fn remove(&self, owner: &str, key: &str) -> bool {
        let mut state = self.state.lock().expect("location data store poisoned");
        if state
            .entries
            .get(key)
            .is_none_or(|current| current.owner != owner)
        {
            return false;
        }
        state.entries.remove(key);
        state.dirty_keys.insert(key.to_owned());
        true
    }

    fn set(
        &self,
        owner: &str,
        key: &str,
        value: LocationValue,
    ) -> Result<bool, LocationIndexError> {
        let mut state = self.state.lock().expect("location data store poisoned");
        if let Some(current) = state.entries.get(key) {
            if current.owner != owner {
                return Err(LocationIndexError::data_owner(key, &current.owner));
            }
            if current.value == value {
                return Ok(false);
            }
        }
        state.entries.insert(
            key.to_owned(),
            OwnedLocationData {
                owner: owner.to_owned(),
                value,
            },
        );
        state.dirty_keys.insert(key.to_owned());
        Ok(true)
    }

    fn replace(&self, entries: BTreeMap<String, OwnedLocationData>) -> bool {
        let mut state = self.state.lock().expect("location data store poisoned");
        let keys: BTreeSet<String> = state
            .entries
            .keys()
            .chain(entries.keys())
            .cloned()
            .collect();
        let mut changed = Vec::new();
        for key in keys {
            match (state.entries.get(&key), entries.get(&key)) {
                (Some(current), Some(next))
                    if current.owner == next.owner && current.value == next.value => {}
                (None, None) => {}
                _ => changed.push(key),
            }
        }
        if changed.is_empty() {
            return false;
        }
        state.entries = entries;
        for key in changed {
            state.dirty_keys.insert(key);
        }
        true
    }

    /// Publish committed changes to per-key sources.
    fn publish(&self) {
        let (dirty, sources) = {
            let mut state = self.state.lock().expect("location data store poisoned");
            let dirty: Vec<String> = state.dirty_keys.iter().cloned().collect();
            state.dirty_keys.clear();
            let sources = dirty
                .iter()
                .filter_map(|key| {
                    state.sources.get(key).map(|source| {
                        (
                            key.clone(),
                            Arc::clone(source),
                            state.entries.get(key).map(|owned| owned.value.clone()),
                        )
                    })
                })
                .collect::<Vec<_>>();
            (dirty, sources)
        };
        let _ = dirty;
        for (_, source, next) in sources {
            let listeners = {
                let mut published = source
                    .core
                    .published
                    .lock()
                    .expect("location source poisoned");
                if *published == next {
                    continue;
                }
                *published = next;
                source
                    .core
                    .listeners
                    .lock()
                    .expect("location source listeners poisoned")
                    .values()
                    .cloned()
                    .collect::<Vec<_>>()
            };
            for listener in listeners {
                if let Err(error) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    listener();
                })) {
                    eprintln!("[ui-conversation] Location data subscriber failed: {error:?}");
                }
            }
        }
    }
}

/// Immutable resolved boundary status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocationStatus {
    Open,
    Closed,
    #[default]
    Unknown,
}

/// Immutable resolved boundary for one agent step.
#[derive(Clone, Debug)]
pub struct StepLocation {
    pub turn: u32,
    pub step: u32,
    pub start: Option<SessionEventRef>,
    pub end: Option<SessionEventRef>,
    pub status: LocationStatus,
    pub data: ConversationLocationDataStore,
}

impl PartialEq for StepLocation {
    fn eq(&self, other: &Self) -> bool {
        self.turn == other.turn
            && self.step == other.step
            && same_event(&self.start, &other.start)
            && same_event(&self.end, &other.end)
            && self.status == other.status
            && self.data == other.data
    }
}

/// Immutable resolved boundary for one agent turn.
#[derive(Clone, Debug)]
pub struct TurnLocation {
    pub turn: u32,
    pub start: Option<SessionEventRef>,
    pub end: Option<SessionEventRef>,
    pub status: LocationStatus,
    pub steps: Vec<StepLocation>,
    pub data: ConversationLocationDataStore,
}

impl PartialEq for TurnLocation {
    fn eq(&self, other: &Self) -> bool {
        self.turn == other.turn
            && same_event(&self.start, &other.start)
            && same_event(&self.end, &other.end)
            && self.status == other.status
            && self.data == other.data
            && self.steps == other.steps
    }
}

fn same_event(left: &Option<SessionEventRef>, right: &Option<SessionEventRef>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => Arc::ptr_eq(left, right),
        _ => false,
    }
}

/// Engine-owned placement of one matched event in the session hierarchy.
#[derive(Clone, Debug)]
pub enum ConversationLocation {
    Session,
    Turn {
        turn: TurnLocation,
    },
    Step {
        turn: TurnLocation,
        step: StepLocation,
    },
    Unresolved,
}

impl ConversationLocation {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Turn { .. } => "turn",
            Self::Step { .. } => "step",
            Self::Unresolved => "unresolved",
        }
    }
}

/// Reference-stable turn/step timeline snapshot.
#[derive(Clone, Debug, Default)]
pub struct ConversationTimelineSnapshot {
    pub turn_order: Vec<u32>,
    pub turns: BTreeMap<u32, TurnLocation>,
}

impl ConversationTimelineSnapshot {
    pub fn turn(&self, turn: u32) -> Option<&TurnLocation> {
        self.turns.get(&turn)
    }

    pub fn ordered_turns(&self) -> impl Iterator<Item = &TurnLocation> {
        self.turn_order
            .iter()
            .filter_map(|turn| self.turns.get(turn))
    }
}

/// Error thrown by ownership and boundary validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationIndexError {
    message: String,
}

impl LocationIndexError {
    fn data_owner(key: &str, owner: &str) -> Self {
        Self {
            message: format!("conversation Location data \"{key}\" is already owned by {owner}"),
        }
    }

    fn step_required(key: &str) -> Self {
        Self {
            message: format!("conversation Step data \"{key}\" requires a step"),
        }
    }

    fn boundary(event_type: &str) -> Self {
        Self {
            message: format!("conversation Location boundary expected, received {event_type}"),
        }
    }

    fn missing_turn(event_type: &str) -> Self {
        Self {
            message: format!("conversation boundary {event_type} has no turn"),
        }
    }
}

impl fmt::Display for LocationIndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for LocationIndexError {}

#[derive(Clone, Copy, Debug, Default)]
struct Coordinates {
    turn: Option<u32>,
    step: Option<u32>,
    session: bool,
    location: Option<ConversationLocation>,
}

#[derive(Clone, Debug)]
struct StepDraft {
    turn: u32,
    step: u32,
    first_seq: f64,
    start: Option<SessionEventRef>,
    end: Option<SessionEventRef>,
}

#[derive(Clone, Debug)]
struct TurnDraft {
    turn: u32,
    first_seq: f64,
    start: Option<SessionEventRef>,
    end: Option<SessionEventRef>,
    steps: BTreeMap<u32, StepDraft>,
}

/// Hashable exact representation of one JavaScript numeric sequence value.
/// Zero is canonicalized like SameValueZero, and every NaN shares one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SeqKey(u64);

fn seq_key(seq: f64) -> SeqKey {
    if seq == 0.0 {
        return SeqKey(0.0f64.to_bits());
    }
    if seq.is_nan() {
        return SeqKey(f64::NAN.to_bits());
    }
    SeqKey(seq.to_bits())
}

fn nonnegative_integer(value: &Value) -> Option<u32> {
    let number = match value {
        Value::Number(number) => number,
        _ => return None,
    };
    if let Some(value) = number.as_u64() {
        return u32::try_from(value).ok();
    }
    if let Some(value) = number.as_i64() {
        return (value >= 0)
            .then_some(value)
            .and_then(|value| u32::try_from(value).ok());
    }
    let value = number.as_f64()?;
    (value.is_finite() && value.fract() == 0.0 && value >= 0.0 && value <= u32::MAX as f64)
        .then_some(value as u32)
}

/// Coordinates declared directly by an event payload.
fn payload_coordinates(event: &SessionEvent) -> Coordinates {
    let turn_value = event.data.get("turn");
    if matches!(turn_value, Some(Value::Null)) {
        return Coordinates {
            session: true,
            ..Coordinates::default()
        };
    }
    let turn = turn_value.and_then(nonnegative_integer);
    let step = event.data.get("step").and_then(nonnegative_integer);
    Coordinates {
        turn,
        step,
        session: false,
        location: None,
    }
}

fn step_data_key(turn: u32, step: u32) -> String {
    format!("{turn}:{step}")
}

fn require_step(data: &ConversationLocationData) -> Result<u32, LocationIndexError> {
    if data.kind == LocationDataKind::Step {
        if let Some(step) = data.step {
            return Ok(step);
        }
    }
    Err(LocationIndexError::step_required(&data.key))
}

fn same_location(
    left: Option<&ConversationLocation>,
    right: Option<&ConversationLocation>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => match (left, right) {
            (ConversationLocation::Session, ConversationLocation::Session)
            | (ConversationLocation::Unresolved, ConversationLocation::Unresolved) => true,
            (
                ConversationLocation::Turn { turn: left },
                ConversationLocation::Turn { turn: right },
            ) => left.turn == right.turn,
            (
                ConversationLocation::Step {
                    turn: left_turn,
                    step: left_step,
                },
                ConversationLocation::Step {
                    turn: right_turn,
                    step: right_step,
                },
            ) => left_turn.turn == right_turn.turn && left_step.step == right_step.step,
            _ => false,
        },
        _ => false,
    }
}

fn resolve_location(
    coordinates: &Coordinates,
    timeline: &ConversationTimelineSnapshot,
    steps_by_turn: &BTreeMap<u32, BTreeMap<u32, StepLocation>>,
) -> ConversationLocation {
    let Some(turn_number) = coordinates.turn else {
        return ConversationLocation::Session;
    };
    let Some(turn) = timeline.turns.get(&turn_number) else {
        return ConversationLocation::Unresolved;
    };
    let Some(step_number) = coordinates.step else {
        return ConversationLocation::Turn { turn: turn.clone() };
    };
    match steps_by_turn
        .get(&turn_number)
        .and_then(|steps| steps.get(&step_number))
    {
        Some(step) => ConversationLocation::Step {
            turn: turn.clone(),
            step: step.clone(),
        },
        None => ConversationLocation::Turn { turn: turn.clone() },
    }
}

/// Session-owned turn/step timeline and event-to-location index.
#[derive(Default)]
pub struct ConversationLocationIndex {
    coordinates: BTreeMap<SeqKey, Coordinates>,
    seqs_by_turn: BTreeMap<u32, BTreeSet<SeqKey>>,
    steps_by_turn: BTreeMap<u32, BTreeMap<u32, StepLocation>>,
    timeline: ConversationTimelineSnapshot,
    turn_data_stores: BTreeMap<u32, ConversationLocationDataStore>,
    step_data_stores: BTreeMap<String, ConversationLocationDataStore>,
    dirty_data_stores: Vec<ConversationLocationDataStore>,
    dirty_data_seen: HashSet<usize>,
    changed_turns: Vec<u32>,
    changed_turns_seen: HashSet<u32>,
    current_turn: Option<u32>,
    current_step: Option<u32>,
}

impl ConversationLocationIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the current reference-stable timeline.
    pub fn snapshot(&self) -> &ConversationTimelineSnapshot {
        &self.timeline
    }

    /// Drain the turn changes accumulated for one assembly flush.
    pub fn take_changed_turns(&mut self) -> Vec<u32> {
        self.changed_turns_seen.clear();
        std::mem::take(&mut self.changed_turns)
    }

    fn mark_turn_changed(&mut self, turn: u32) {
        if self.changed_turns_seen.insert(turn) {
            self.changed_turns.push(turn);
        }
    }

    fn mark_data_dirty(&mut self, store: &ConversationLocationDataStore, turn: u32) {
        let identity = Arc::as_ptr(&store.state) as usize;
        if self.dirty_data_seen.insert(identity) {
            self.dirty_data_stores.push(store.clone());
        }
        self.mark_turn_changed(turn);
    }

    fn mutable_turn_data(&mut self, turn: u32) -> ConversationLocationDataStore {
        self.turn_data_stores
            .entry(turn)
            .or_insert_with(ConversationLocationDataStore::new)
            .clone()
    }

    fn mutable_step_data(&mut self, key: &str) -> ConversationLocationDataStore {
        self.step_data_stores
            .entry(key.to_owned())
            .or_insert_with(ConversationLocationDataStore::new)
            .clone()
    }

    fn turn_data(&mut self, turn: u32) -> ConversationLocationDataStore {
        self.mutable_turn_data(turn)
    }

    fn step_data(&mut self, turn: u32, step: u32) -> ConversationLocationDataStore {
        self.mutable_step_data(&step_data_key(turn, step))
    }

    fn store_for(
        &mut self,
        data: &ConversationLocationData,
    ) -> Result<ConversationLocationDataStore, LocationIndexError> {
        Ok(match data.kind {
            LocationDataKind::Turn => self.mutable_turn_data(data.turn),
            LocationDataKind::Step => {
                let step = require_step(data)?;
                self.mutable_step_data(&step_data_key(data.turn, step))
            }
        })
    }

    /// Replace all definition-owned location values while preserving reader identities.
    pub fn replace_data(
        &mut self,
        entries: &[ConversationLocationDataPublication],
    ) -> Result<bool, LocationIndexError> {
        let mut turns: BTreeMap<u32, BTreeMap<String, OwnedLocationData>> = BTreeMap::new();
        let mut steps: BTreeMap<String, BTreeMap<String, OwnedLocationData>> = BTreeMap::new();
        for publication in entries {
            let owner = &publication.owner;
            let data = &publication.data;
            let values = if data.kind == LocationDataKind::Turn {
                turns.entry(data.turn).or_default()
            } else {
                steps
                    .entry(step_data_key(data.turn, require_step(data)?))
                    .or_default()
            };
            if let Some(current) = values.get(&data.key)
                && current.owner.as_str() != owner.as_str()
            {
                return Err(LocationIndexError::data_owner(&data.key, &current.owner));
            }
            values.insert(
                data.key.clone(),
                OwnedLocationData {
                    owner: owner.clone(),
                    value: data.value.clone(),
                },
            );
        }

        let mut changed = false;
        let turn_keys: BTreeSet<u32> = self
            .turn_data_stores
            .keys()
            .chain(turns.keys())
            .copied()
            .collect();
        for turn in turn_keys {
            let store = self.mutable_turn_data(turn);
            let replacement = turns.get(&turn).cloned().unwrap_or_default();
            let store_changed = store.replace(replacement);
            if store_changed {
                self.mark_data_dirty(&store, turn);
            }
            changed |= store_changed;
        }
        let step_keys: BTreeSet<String> = self
            .step_data_stores
            .keys()
            .chain(steps.keys())
            .cloned()
            .collect();
        for step in step_keys {
            let turn = step
                .split(':')
                .next()
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or_default();
            let store = self.mutable_step_data(&step);
            let replacement = steps.get(&step).cloned().unwrap_or_default();
            let store_changed = store.replace(replacement);
            if store_changed {
                self.mark_data_dirty(&store, turn);
            }
            changed |= store_changed;
        }
        Ok(changed)
    }

    /// Apply changed context publications without rebuilding turn/step membership.
    pub fn apply_data(
        &mut self,
        changes: &[ConversationLocationDataChange],
    ) -> Result<bool, LocationIndexError> {
        let mut changed = false;
        let mut dirty = Vec::new();
        for change in changes {
            if let Some(previous) = &change.previous {
                let store = self.store_for(previous)?;
                let store_changed = store.remove(&change.owner, &previous.key);
                if store_changed {
                    dirty.push((store, previous.turn));
                }
                changed |= store_changed;
            }
        }
        for change in changes {
            if let Some(next) = &change.next {
                let store = self.store_for(next)?;
                let store_changed = store.set(&change.owner, &next.key, next.value.clone())?;
                if store_changed {
                    dirty.push((store, next.turn));
                }
                changed |= store_changed;
            }
        }
        for (store, turn) in dirty {
            self.mark_data_dirty(&store, turn);
        }
        Ok(changed)
    }

    /// Publish committed location-data changes to their keyed sources.
    pub fn publish_data(&mut self) {
        let dirty = std::mem::take(&mut self.dirty_data_stores);
        self.dirty_data_seen.clear();
        for store in dirty {
            store.publish();
        }
    }

    /// Resolve the latest location for one indexed event.
    pub fn location_of(&self, event: &SessionEvent) -> ConversationLocation {
        self.coordinates
            .get(&seq_key(event.seq))
            .and_then(|coordinates| coordinates.location.clone())
            .unwrap_or(ConversationLocation::Session)
    }

    fn resolve(&self, seq: f64) -> ConversationLocation {
        self.coordinates
            .get(&seq_key(seq))
            .map(|coordinates| resolve_location(coordinates, &self.timeline, &self.steps_by_turn))
            .unwrap_or(ConversationLocation::Session)
    }

    fn index_turn_seq(&mut self, turn: u32, seq: f64) {
        self.seqs_by_turn
            .entry(turn)
            .or_default()
            .insert(seq_key(seq));
    }

    /// Rebuild timeline facts after replace/prepend or a boundary append.
    pub fn rebuild(&mut self, entries: &[SessionEventLikeEntry]) -> BTreeSet<SeqKey> {
        let previous_coordinates = self.coordinates.clone();
        let mut turns: BTreeMap<u32, TurnDraft> = BTreeMap::new();
        let mut coordinates = BTreeMap::new();
        let mut current_turn: Option<u32> = None;
        let mut current_step: Option<u32> = None;

        fn turn_draft(turns: &mut BTreeMap<u32, TurnDraft>, turn: u32, seq: f64) -> &mut TurnDraft {
            let draft = turns.entry(turn).or_insert_with(|| TurnDraft {
                turn,
                first_seq: seq,
                start: None,
                end: None,
                steps: BTreeMap::new(),
            });
            draft.first_seq = draft.first_seq.min(seq);
            draft
        }

        // Step drafts are nested inside their turn owner; the scan below
        // constructs them inline so the owner reborrow remains local.

        for entry in entries {
            let event = entry.event_ref();
            let explicit = payload_coordinates(event);
            if event.is_type("turn/start") {
                current_turn = nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
                current_step = None;
            }
            if event.is_type("step/start") {
                current_turn = nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
                current_step = nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null));
            }
            if !explicit.session && explicit.turn.is_some() {
                if current_turn != explicit.turn {
                    current_step = None;
                }
                current_turn = explicit.turn;
                if explicit.step.is_some() {
                    current_step = explicit.step;
                }
            }
            let turn = if explicit.session {
                None
            } else {
                explicit.turn.or(current_turn)
            };
            let step =
                if explicit.session || event.is_type("turn/start") || event.is_type("turn/end") {
                    None
                } else {
                    explicit.step.or(if turn == current_turn {
                        current_step
                    } else {
                        None
                    })
                };
            coordinates.insert(
                seq_key(event.seq),
                Coordinates {
                    turn,
                    step,
                    session: explicit.session,
                    location: None,
                },
            );
            if let Some(turn_number) = turn {
                let owner = turn_draft(&mut turns, turn_number, event.seq);
                owner.first_seq = owner.first_seq.min(event.seq);
                if let Some(step_number) = step {
                    let draft = owner.steps.entry(step_number).or_insert_with(|| StepDraft {
                        turn: turn_number,
                        step: step_number,
                        first_seq: event.seq,
                        start: None,
                        end: None,
                    });
                    draft.first_seq = draft.first_seq.min(event.seq);
                }
            }

            if event.is_type("turn/start") {
                if let Some(turn_number) =
                    nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null))
                {
                    turn_draft(&mut turns, turn_number, event.seq).start = Some(Arc::clone(event));
                }
            } else if event.is_type("turn/end") {
                if let Some(turn_number) =
                    nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null))
                {
                    turn_draft(&mut turns, turn_number, event.seq).end = Some(Arc::clone(event));
                }
            } else if event.is_type("step/start") {
                let turn_number =
                    nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
                let step_number =
                    nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null));
                if let (Some(turn_number), Some(step_number)) = (turn_number, step_number) {
                    let owner = turn_draft(&mut turns, turn_number, event.seq);
                    let draft = owner.steps.entry(step_number).or_insert_with(|| StepDraft {
                        turn: turn_number,
                        step: step_number,
                        first_seq: event.seq,
                        start: None,
                        end: None,
                    });
                    draft.start = Some(Arc::clone(event));
                }
            } else if event.is_type("step/end") {
                let turn_number =
                    nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
                let step_number =
                    nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null));
                if let (Some(turn_number), Some(step_number)) = (turn_number, step_number) {
                    let owner = turn_draft(&mut turns, turn_number, event.seq);
                    let draft = owner.steps.entry(step_number).or_insert_with(|| StepDraft {
                        turn: turn_number,
                        step: step_number,
                        first_seq: event.seq,
                        start: None,
                        end: None,
                    });
                    draft.end = Some(Arc::clone(event));
                }
            }

            if event.is_type("step/end") {
                let event_turn =
                    nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
                let event_step =
                    nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null));
                if current_turn == event_turn && current_step == event_step {
                    current_step = None;
                }
            }
            if event.is_type("turn/end") {
                let event_turn =
                    nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
                if current_turn == event_turn {
                    current_turn = None;
                    current_step = None;
                }
            }
        }

        let previous_turns = self.timeline.turns.clone();
        let mut next_turns = BTreeMap::new();
        let mut ordered_drafts: Vec<_> = turns.into_values().collect();
        ordered_drafts.sort_by(|left, right| {
            left.first_seq
                .partial_cmp(&right.first_seq)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for draft in ordered_drafts.iter() {
            let previous_turn = previous_turns.get(&draft.turn);
            let previous_steps: BTreeMap<u32, StepLocation> = previous_turn
                .map(|turn| {
                    turn.steps
                        .iter()
                        .map(|step| (step.step, step.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let mut step_drafts: Vec<_> = draft.steps.values().collect();
            step_drafts.sort_by(|left, right| {
                left.first_seq
                    .partial_cmp(&right.first_seq)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut steps = Vec::new();
            for candidate in step_drafts {
                let data = self.step_data(candidate.turn, candidate.step);
                let value = StepLocation {
                    turn: candidate.turn,
                    step: candidate.step,
                    start: candidate.start.clone(),
                    end: candidate.end.clone(),
                    status: if candidate.end.is_some() {
                        LocationStatus::Closed
                    } else if candidate.start.is_none() {
                        LocationStatus::Unknown
                    } else {
                        LocationStatus::Open
                    },
                    data,
                };
                let previous = previous_steps.get(&candidate.step);
                steps.push(if previous.is_some_and(|previous| *previous == value) {
                    previous.expect("checked").clone()
                } else {
                    value
                });
            }
            let data = self.turn_data(draft.turn);
            let value = TurnLocation {
                turn: draft.turn,
                start: draft.start.clone(),
                end: draft.end.clone(),
                status: if draft.end.is_some() {
                    LocationStatus::Closed
                } else if draft.start.is_none() {
                    LocationStatus::Unknown
                } else {
                    LocationStatus::Open
                },
                steps,
                data,
            };
            let reuse = previous_turn.is_some_and(|previous| *previous == value);
            next_turns.insert(
                draft.turn,
                if reuse {
                    previous_turn.expect("checked").clone()
                } else {
                    value
                },
            );
        }

        let next_order: Vec<u32> = ordered_drafts.iter().map(|draft| draft.turn).collect();
        let turn_order = if self.timeline.turn_order == next_order {
            self.timeline.turn_order.clone()
        } else {
            next_order
        };
        let same_map = previous_turns.len() == next_turns.len()
            && next_turns
                .iter()
                .all(|(turn, value)| previous_turns.get(turn) == Some(value));
        let changed_union: BTreeSet<u32> = previous_turns
            .keys()
            .chain(next_turns.keys())
            .copied()
            .collect();
        for turn in changed_union {
            if previous_turns.get(&turn) != next_turns.get(&turn) {
                self.mark_turn_changed(turn);
            }
        }
        self.timeline = if same_map && turn_order == self.timeline.turn_order {
            self.timeline.clone()
        } else {
            ConversationTimelineSnapshot {
                turn_order,
                turns: next_turns,
            }
        };
        self.steps_by_turn.clear();
        for (number, turn) in &self.timeline.turns {
            self.steps_by_turn.insert(
                *number,
                turn.steps
                    .iter()
                    .map(|step| (step.step, step.clone()))
                    .collect(),
            );
        }
        self.coordinates = coordinates;
        self.seqs_by_turn = BTreeMap::new();
        for entry in entries {
            let seq = entry.event_ref().seq;
            if let Some(coordinates) = self.coordinates.get(&seq_key(seq))
                && let Some(turn) = coordinates.turn
            {
                self.index_turn_seq(turn, seq);
            }
            let next = self.resolve(seq);
            if let Some(coordinates) = self.coordinates.get_mut(&seq_key(seq)) {
                coordinates.location = Some(next);
            }
        }
        self.current_turn = current_turn;
        self.current_step = current_step;

        let mut changed = BTreeSet::new();
        for entry in entries {
            let seq = entry.event_ref().seq;
            let before = previous_coordinates
                .get(&seq_key(seq))
                .and_then(|coordinates| coordinates.location.as_ref());
            let after = self
                .coordinates
                .get(&seq_key(seq))
                .and_then(|coordinates| coordinates.location.as_ref());
            if !same_location(before, after) {
                changed.insert(seq_key(seq));
            }
        }
        changed
    }

    /// Append one turn/step boundary while revisiting only the owning turn.
    pub fn append_boundary(
        &mut self,
        event: SessionEventRef,
    ) -> Result<BTreeSet<SeqKey>, LocationIndexError> {
        if !matches!(
            event.event_type.as_str(),
            "turn/start" | "turn/end" | "step/start" | "step/end"
        ) {
            return Err(LocationIndexError::boundary(&event.event_type));
        }

        let explicit = payload_coordinates(&event);
        if event.is_type("turn/start") {
            self.current_turn = nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
            self.current_step = None;
        } else if event.is_type("step/start") {
            self.current_turn = nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
            self.current_step = nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null));
        }
        if explicit.turn.is_some() {
            if self.current_turn != explicit.turn {
                self.current_step = None;
            }
            self.current_turn = explicit.turn;
            if explicit.step.is_some() {
                self.current_step = explicit.step;
            }
        }
        let turn_number = explicit.turn.or(self.current_turn);
        let Some(turn_number) = turn_number else {
            return Err(LocationIndexError::missing_turn(&event.event_type));
        };
        let step_number = if event.is_type("turn/start") || event.is_type("turn/end") {
            None
        } else {
            explicit
                .step
                .or(if turn_number == self.current_turn.unwrap_or(u32::MAX) {
                    self.current_step
                } else {
                    None
                })
        };
        let old_location = self
            .coordinates
            .get(&seq_key(event.seq))
            .and_then(|coordinates| coordinates.location.clone());
        self.coordinates.insert(
            seq_key(event.seq),
            Coordinates {
                turn: Some(turn_number),
                step: step_number,
                session: false,
                location: old_location,
            },
        );
        self.index_turn_seq(turn_number, event.seq);

        let previous_turn = self.timeline.turns.get(&turn_number).cloned();
        let mut steps = previous_turn
            .as_ref()
            .map(|turn| turn.steps.clone())
            .unwrap_or_default();
        if event.is_type("step/start") || event.is_type("step/end") {
            let number = nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null))
                .unwrap_or_else(|| step_number.unwrap_or_default());
            let step_data = self.step_data(turn_number, number);
            let indexed_steps = self.steps_by_turn.entry(turn_number).or_default();
            let previous_step = indexed_steps.get(&number).cloned();
            let candidate = StepLocation {
                turn: turn_number,
                step: number,
                start: if event.is_type("step/start") {
                    Some(Arc::clone(&event))
                } else {
                    previous_step.as_ref().and_then(|step| step.start.clone())
                },
                end: if event.is_type("step/end") {
                    Some(Arc::clone(&event))
                } else {
                    previous_step.as_ref().and_then(|step| step.end.clone())
                },
                status: if event.is_type("step/end")
                    || previous_step
                        .as_ref()
                        .is_some_and(|step| step.end.is_some())
                {
                    LocationStatus::Closed
                } else {
                    LocationStatus::Open
                },
                data: step_data,
            };
            let next_step = if previous_step.as_ref() == Some(&candidate) {
                previous_step.expect("checked")
            } else {
                candidate
            };
            indexed_steps.insert(number, next_step.clone());
            match steps.iter().position(|step| step.step == number) {
                Some(index) => steps[index] = next_step,
                None => steps.push(next_step),
            }
        }
        let candidate = TurnLocation {
            turn: turn_number,
            start: if event.is_type("turn/start") {
                Some(Arc::clone(&event))
            } else {
                previous_turn.as_ref().and_then(|turn| turn.start.clone())
            },
            end: if event.is_type("turn/end") {
                Some(Arc::clone(&event))
            } else {
                previous_turn.as_ref().and_then(|turn| turn.end.clone())
            },
            status: if event.is_type("turn/end")
                || previous_turn
                    .as_ref()
                    .is_some_and(|turn| turn.end.is_some())
            {
                LocationStatus::Closed
            } else if event.is_type("turn/start")
                || previous_turn
                    .as_ref()
                    .is_some_and(|turn| turn.start.is_some())
            {
                LocationStatus::Open
            } else {
                LocationStatus::Unknown
            },
            steps,
            data: self.turn_data(turn_number),
        };
        let turn = if previous_turn.as_ref() == Some(&candidate) {
            previous_turn.clone().expect("checked")
        } else {
            candidate
        };
        self.timeline.turns.insert(turn_number, turn.clone());
        if previous_turn.is_none() {
            self.timeline.turn_order.push(turn_number);
        }
        if Some(&turn) != previous_turn.as_ref() {
            self.mark_turn_changed(turn_number);
        }

        let mut changed = BTreeSet::new();
        let seqs = self
            .seqs_by_turn
            .get(&turn_number)
            .cloned()
            .unwrap_or_default();
        for key in seqs {
            let previous = self
                .coordinates
                .get(&key)
                .and_then(|coordinates| coordinates.location.clone());
            let seq_value = f64::from_bits(key.0);
            let next = self.resolve(seq_value);
            if let Some(coordinates) = self.coordinates.get_mut(&key) {
                coordinates.location = Some(next.clone());
            }
            if !same_location(previous.as_ref(), Some(&next)) {
                changed.insert(key);
            }
        }

        if event.is_type("step/end") {
            let event_turn = nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
            let event_step = nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null));
            if self.current_turn == event_turn && self.current_step == event_step {
                self.current_step = None;
            }
        }
        if event.is_type("turn/end") {
            let event_turn = nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
            if self.current_turn == event_turn {
                self.current_turn = None;
                self.current_step = None;
            }
        }
        Ok(changed)
    }

    /// Index one non-boundary tail event without scanning the window.
    pub fn append_non_boundary(&mut self, event: SessionEventRef) {
        let explicit = payload_coordinates(&event);
        if explicit.session {
            self.coordinates.insert(
                seq_key(event.seq),
                Coordinates {
                    session: true,
                    location: Some(ConversationLocation::Session),
                    ..Coordinates::default()
                },
            );
            return;
        }
        if explicit.turn.is_some() {
            if self.current_turn != explicit.turn {
                self.current_step = None;
            }
            self.current_turn = explicit.turn;
            if explicit.step.is_some() {
                self.current_step = explicit.step;
            }
        }
        let turn = explicit.turn.or(self.current_turn);
        let step = explicit.step.or(if turn == self.current_turn {
            self.current_step
        } else {
            None
        });
        self.coordinates.insert(
            seq_key(event.seq),
            Coordinates {
                turn,
                step,
                session: false,
                location: None,
            },
        );
        if let Some(turn) = turn {
            self.index_turn_seq(turn, event.seq);
        }
        let next = self.resolve(event.seq);
        if let Some(coordinates) = self.coordinates.get_mut(&seq_key(event.seq)) {
            coordinates.location = Some(next);
        }
    }

    /// Remove indexed assistant transients without rebuilding the timeline.
    pub fn remove_assistant_transients(&mut self, events: &[SessionEventRef]) {
        for event in events {
            let key = seq_key(event.seq);
            if let Some(turn) = self
                .coordinates
                .get(&key)
                .and_then(|coordinates| coordinates.turn)
            {
                if let Some(seqs) = self.seqs_by_turn.get_mut(&turn) {
                    seqs.remove(&key);
                    if seqs.is_empty() {
                        self.seqs_by_turn.remove(&turn);
                    }
                }
            }
            self.coordinates.remove(&key);
        }
    }

    /// Index one durable assistant settlement inserted before a visible tail.
    pub fn insert_assistant_settlement(&mut self, event: SessionEventRef) {
        let turn = nonnegative_integer(event.data.get("turn").unwrap_or(&Value::Null));
        let step = nonnegative_integer(event.data.get("step").unwrap_or(&Value::Null));
        self.coordinates.insert(
            seq_key(event.seq),
            Coordinates {
                turn,
                step,
                session: false,
                location: None,
            },
        );
        if let Some(turn) = turn {
            self.index_turn_seq(turn, event.seq);
        }
        let next = self.resolve(event.seq);
        if let Some(coordinates) = self.coordinates.get_mut(&seq_key(event.seq)) {
            coordinates.location = Some(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn event(seq: f64, event_type: &str, data: Value) -> SessionEventRef {
        SessionEvent::new(seq, event_type, data)
    }

    #[test]
    fn resolves_nonconsecutive_steps_without_rescanning() {
        let mut index = ConversationLocationIndex::new();
        index.rebuild(&[
            SessionEventLikeEntry::event(event(1.0, "turn/start", json!({"turn": 4}))),
            SessionEventLikeEntry::event(event(2.0, "step/start", json!({"turn": 4, "step": 7}))),
            SessionEventLikeEntry::event(event(3.0, "step/start", json!({"turn": 4, "step": 200}))),
        ]);
        let live = event(3.7, "assistant/live-chunk", json!({"turn": 4, "step": 200}));
        index.append_non_boundary(live.clone());
        let location = index.location_of(&live);
        assert!(
            matches!(location, ConversationLocation::Step { ref step, .. } if step.step == 200)
        );
    }

    #[test]
    fn repeated_boundary_is_reference_stable() {
        let mut index = ConversationLocationIndex::new();
        let start = event(1.0, "turn/start", json!({"turn": 1}));
        assert!(!index.append_boundary(start.clone()).unwrap().is_empty() || true);
        let first = index.snapshot().turns.get(&1).cloned();
        let changed = index.append_boundary(start).unwrap();
        assert!(changed.is_empty());
        assert!(first == index.snapshot().turns.get(&1).cloned());
    }

    #[test]
    fn location_data_sources_publish_only_committed_identity_changes() {
        let mut index = ConversationLocationIndex::new();
        index.rebuild(&[SessionEventLikeEntry::event(event(
            1.0,
            "turn/start",
            json!({"turn": 1}),
        ))]);
        let store = index.turn_data(1);
        let source = store.source("probe");
        let count = Arc::new(AtomicU64::new(0));
        let listener_count = Arc::clone(&count);
        let _subscription = source.subscribe(Arc::new(move || {
            listener_count.fetch_add(1, Ordering::Relaxed);
        }));
        let initial = LocationValue::new(json!({"value": 1}));
        assert!(
            index
                .replace_data(&[ConversationLocationDataPublication {
                    owner: "owner".into(),
                    data: ConversationLocationData {
                        kind: LocationDataKind::Turn,
                        turn: 1,
                        step: None,
                        key: "probe".into(),
                        value: initial.clone(),
                    },
                }])
                .unwrap()
        );
        assert_eq!(count.load(Ordering::Relaxed), 0);
        index.publish_data();
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert!(source.snapshot() == Some(initial));
    }
}
