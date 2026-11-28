//! Target-neutral incremental Conversation assembly.
//!
//! This is the native Rust port of `client/conversation/assembler.ts`.  The
//! TypeScript engine is deliberately presentation-neutral: business plugins
//! match Session events into stable contexts, reducers maintain context state,
//! and registered target builders materialize view snapshots.  Rust keeps the
//! same ownership and publication state machine while representing plugin
//! state and node payloads as JSON values, the representation used at every
//! client boundary in the native rewrite.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::rc::Rc;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Sequence number used by Session history.  Durable events use integers;
/// transient live rows can occupy fractional positions inside that sequence.
pub type EventSeq = f64;

fn seq_key(seq: EventSeq) -> u64 {
    seq.to_bits()
}

fn compare_seq(left: EventSeq, right: EventSeq) -> Ordering {
    left.partial_cmp(&right).unwrap_or(Ordering::Equal)
}

/// Durable or transient Session event envelope consumed by the assembler.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionEventLike {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: EventSeq,
    pub time: i64,
    #[serde(default)]
    pub data: Value,
}

impl SessionEventLike {
    pub fn new(kind: impl Into<String>, seq: EventSeq, data: Value) -> Self {
        Self {
            kind: kind.into(),
            seq,
            time: 0,
            data,
        }
    }
}

/// Wrapper used by the Client history transport.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SessionEventLikeEntry {
    Event { event: SessionEventLike },
    Transient { event: SessionEventLike },
}

impl SessionEventLikeEntry {
    pub fn event(event: SessionEventLike) -> Self {
        Self::Event { event }
    }

    pub fn transient(event: SessionEventLike) -> Self {
        Self::Transient { event }
    }

    pub fn event_ref(&self) -> &SessionEventLike {
        match self {
            Self::Event { event } | Self::Transient { event } => event,
        }
    }

    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Transient { .. })
    }
}

/// Requested publication cadence; rank order is significant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConversationPublication {
    #[default]
    None,
    AnimationFrame,
    Immediate,
}

impl ConversationPublication {
    pub fn maximum(self, other: Self) -> Self {
        if self >= other { self } else { other }
    }
}

/// Lifecycle role assigned by a node definition's matcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationMatchRole {
    Start,
    Update,
}

/// Definition-local identity returned by an event matcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMatchResult {
    pub id: String,
    pub role: ConversationMatchRole,
    pub exclusive: bool,
}

impl ConversationMatchResult {
    pub fn start(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role: ConversationMatchRole::Start,
            exclusive: false,
        }
    }

    pub fn update(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role: ConversationMatchRole::Update,
            exclusive: false,
        }
    }

    pub fn exclusive(mut self) -> Self {
        self.exclusive = true;
        self
    }
}

/// Boundary lifecycle of a turn or step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LocationStatus {
    Open,
    Closed,
    #[default]
    Unknown,
}

/// Keyed business data attached to a location.  Values are published through
/// `ConversationLocationData` and copied into immutable snapshots.
pub type LocationDataValues = BTreeMap<String, Value>;

/// Immutable resolved boundary for one Agent step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StepLocation {
    pub turn: u64,
    pub step: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<SessionEventLike>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<SessionEventLike>,
    pub status: LocationStatus,
    #[serde(default)]
    pub data: LocationDataValues,
}

/// Immutable resolved boundary for one Agent turn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnLocation {
    pub turn: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<SessionEventLike>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<SessionEventLike>,
    pub status: LocationStatus,
    #[serde(default)]
    pub steps: Vec<StepLocation>,
    #[serde(default)]
    pub data: LocationDataValues,
}

/// Engine-owned placement of one matched event in the Session hierarchy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ConversationLocation {
    Session,
    Turn {
        turn: Box<TurnLocation>,
    },
    Step {
        turn: Box<TurnLocation>,
        step: Box<StepLocation>,
    },
    Unresolved,
}

impl Default for ConversationLocation {
    fn default() -> Self {
        Self::Session
    }
}

/// Reference-stable turn/step facts published beside view nodes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConversationTimelineSnapshot {
    pub turn_order: Vec<u64>,
    pub turns: BTreeMap<u64, TurnLocation>,
}

/// One definition-owned value attached to a turn or step.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ConversationLocationData {
    Turn {
        turn: u64,
        key: String,
        value: Value,
    },
    Step {
        turn: u64,
        step: u64,
        key: String,
        value: Value,
    },
}

impl ConversationLocationData {
    pub fn key(&self) -> &str {
        match self {
            Self::Turn { key, .. } | Self::Step { key, .. } => key,
        }
    }

    pub fn turn(&self) -> u64 {
        match self {
            Self::Turn { turn, .. } | Self::Step { turn, .. } => *turn,
        }
    }

    pub fn step(&self) -> Option<u64> {
        match self {
            Self::Turn { .. } => None,
            Self::Step { step, .. } => Some(*step),
        }
    }

    pub fn value(&self) -> &Value {
        match self {
            Self::Turn { value, .. } | Self::Step { value, .. } => value,
        }
    }
}

/// Session-owned turn/step timeline and event-to-location index.
#[derive(Clone, Debug, Default)]
pub struct ConversationLocationIndex {
    coordinates: HashMap<u64, (Option<u64>, Option<u64>)>,
    locations: HashMap<u64, ConversationLocation>,
    seqs_by_turn: HashMap<u64, BTreeSet<u64>>,
    timeline: ConversationTimelineSnapshot,
    changed_turns: BTreeSet<u64>,
    current_turn: Option<u64>,
    current_step: Option<u64>,
}

fn positive_integer(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

fn payload_coordinates(event: &SessionEventLike) -> (bool, Option<u64>, Option<u64>) {
    let data = &event.data;
    if data.get("turn") == Some(&Value::Null) {
        return (true, None, None);
    }
    (
        false,
        positive_integer(data.get("turn")),
        positive_integer(data.get("step")),
    )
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
            (ConversationLocation::Turn { turn: a }, ConversationLocation::Turn { turn: b }) => {
                a.turn == b.turn
            }
            (
                ConversationLocation::Step {
                    turn: at,
                    step: as_,
                },
                ConversationLocation::Step { turn: bt, step: bs },
            ) => at.turn == bt.turn && as_.step == bs.step,
            _ => false,
        },
        _ => false,
    }
}

impl ConversationLocationIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> ConversationTimelineSnapshot {
        self.timeline.clone()
    }

    pub fn take_changed_turns(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.changed_turns)
            .into_iter()
            .collect()
    }

    pub fn location_of(&self, event: &SessionEventLike) -> ConversationLocation {
        self.locations
            .get(&seq_key(event.seq))
            .cloned()
            .unwrap_or(ConversationLocation::Session)
    }

    /// Replace all definition-owned location values.
    pub fn replace_data(
        &mut self,
        entries: &[(String, ConversationLocationData)],
    ) -> Result<bool, String> {
        let mut turn_values: HashMap<u64, LocationDataValues> = HashMap::new();
        let mut step_values: HashMap<(u64, u64), LocationDataValues> = HashMap::new();
        let mut owners: HashMap<(u64, Option<u64>, String), String> = HashMap::new();
        for (owner, data) in entries {
            let key = (data.turn(), data.step(), data.key().to_owned());
            if let Some(existing) = owners.get(&key) {
                if existing != owner {
                    return Err(format!(
                        "conversation Location data \"{}\" is already owned by {existing}",
                        data.key()
                    ));
                }
            }
            owners.insert(key, owner.clone());
            match data {
                ConversationLocationData::Turn { turn, key, value } => {
                    turn_values
                        .entry(*turn)
                        .or_default()
                        .insert(key.clone(), value.clone());
                }
                ConversationLocationData::Step {
                    turn,
                    step,
                    key,
                    value,
                } => {
                    step_values
                        .entry((*turn, *step))
                        .or_default()
                        .insert(key.clone(), value.clone());
                }
            }
        }
        let mut changed = false;
        for turn in self.timeline.turns.values_mut() {
            let next = turn_values.remove(&turn.turn).unwrap_or_default();
            if turn.data != next {
                turn.data = next;
                self.changed_turns.insert(turn.turn);
                changed = true;
            }
            for step in &mut turn.steps {
                let next = step_values
                    .remove(&(step.turn, step.step))
                    .unwrap_or_default();
                if step.data != next {
                    step.data = next;
                    self.changed_turns.insert(turn.turn);
                    changed = true;
                }
            }
        }
        Ok(changed)
    }

    /// Apply incremental publication changes without rebuilding membership.
    pub fn apply_data(
        &mut self,
        changes: &[ConversationLocationDataChange],
    ) -> Result<bool, String> {
        let mut changed = false;
        for change in changes {
            if let Some(previous) = &change.previous {
                changed = self.remove_location_data(&change.owner, previous) || changed;
            }
        }
        for change in changes {
            if let Some(next) = &change.next {
                changed = self.set_location_data(&change.owner, next)? || changed;
            }
        }
        Ok(changed)
    }

    fn remove_location_data(&mut self, owner: &str, data: &ConversationLocationData) -> bool {
        let _ = owner;
        match data {
            ConversationLocationData::Turn { turn, key, .. } => {
                if let Some(location) = self.timeline.turns.get_mut(turn) {
                    let changed = location.data.remove(key).is_some();
                    if changed {
                        self.changed_turns.insert(*turn);
                    }
                    return changed;
                }
            }
            ConversationLocationData::Step {
                turn, step, key, ..
            } => {
                if let Some(location) = self.timeline.turns.get_mut(turn).and_then(|turn| {
                    turn.steps
                        .iter_mut()
                        .find(|candidate| candidate.step == *step)
                }) {
                    let changed = location.data.remove(key).is_some();
                    if changed {
                        self.changed_turns.insert(*turn);
                    }
                    return changed;
                }
            }
        }
        false
    }

    fn set_location_data(
        &mut self,
        owner: &str,
        data: &ConversationLocationData,
    ) -> Result<bool, String> {
        let _ = owner;
        match data {
            ConversationLocationData::Turn { turn, key, value } => {
                if let Some(location) = self.timeline.turns.get_mut(turn) {
                    let old = location.data.insert(key.clone(), value.clone());
                    let changed = old.as_ref() != Some(value);
                    if changed {
                        self.changed_turns.insert(*turn);
                    }
                    return Ok(changed);
                }
            }
            ConversationLocationData::Step {
                turn,
                step,
                key,
                value,
            } => {
                if let Some(location) = self.timeline.turns.get_mut(turn).and_then(|turn| {
                    turn.steps
                        .iter_mut()
                        .find(|candidate| candidate.step == *step)
                }) {
                    let old = location.data.insert(key.clone(), value.clone());
                    let changed = old.as_ref() != Some(value);
                    if changed {
                        self.changed_turns.insert(*turn);
                    }
                    return Ok(changed);
                }
            }
        }
        Ok(false)
    }

    /// Rebuild timeline facts from the complete loaded window.
    pub fn rebuild(&mut self, entries: &[SessionEventLikeEntry]) -> BTreeSet<u64> {
        let previous_locations = self.locations.clone();
        #[derive(Default)]
        struct StepDraft {
            turn: u64,
            step: u64,
            first_seq: EventSeq,
            start: Option<SessionEventLike>,
            end: Option<SessionEventLike>,
        }
        #[derive(Default)]
        struct TurnDraft {
            turn: u64,
            first_seq: EventSeq,
            start: Option<SessionEventLike>,
            end: Option<SessionEventLike>,
            steps: BTreeMap<u64, StepDraft>,
        }

        let mut turns: BTreeMap<u64, TurnDraft> = BTreeMap::new();
        let mut coordinates = HashMap::new();
        let mut current_turn = None;
        let mut current_step = None;

        for entry in entries {
            let event = entry.event_ref();
            let (session, explicit_turn, explicit_step) = payload_coordinates(event);
            if event.kind == "turn/start" {
                current_turn = explicit_turn;
                current_step = None;
            }
            if event.kind == "step/start" {
                current_turn = explicit_turn;
                current_step = explicit_step;
            }
            if !session {
                if let Some(turn) = explicit_turn {
                    if current_turn != Some(turn) {
                        current_step = None;
                    }
                    current_turn = Some(turn);
                    if explicit_step.is_some() {
                        current_step = explicit_step;
                    }
                }
            }
            let turn = if session {
                None
            } else {
                explicit_turn.or(current_turn)
            };
            let step = if session || event.kind == "turn/start" || event.kind == "turn/end" {
                None
            } else {
                explicit_step.or(if turn == current_turn {
                    current_step
                } else {
                    None
                })
            };
            coordinates.insert(seq_key(event.seq), (turn, step));
            if let Some(turn_number) = turn {
                let draft = turns.entry(turn_number).or_insert_with(|| TurnDraft {
                    turn: turn_number,
                    first_seq: event.seq,
                    ..Default::default()
                });
                draft.first_seq = draft.first_seq.min(event.seq);
                if let Some(step_number) = step {
                    let step_draft = draft.steps.entry(step_number).or_insert_with(|| StepDraft {
                        turn: turn_number,
                        step: step_number,
                        first_seq: event.seq,
                        start: None,
                        end: None,
                    });
                    step_draft.first_seq = step_draft.first_seq.min(event.seq);
                }
            }
            if let Some(turn_number) = explicit_turn {
                let draft = turns.entry(turn_number).or_insert_with(|| TurnDraft {
                    turn: turn_number,
                    first_seq: event.seq,
                    ..Default::default()
                });
                match event.kind.as_str() {
                    "turn/start" => draft.start = Some(event.clone()),
                    "turn/end" => draft.end = Some(event.clone()),
                    "step/start" | "step/end" => {
                        if let Some(step_number) = explicit_step {
                            let step_draft =
                                draft.steps.entry(step_number).or_insert_with(|| StepDraft {
                                    turn: turn_number,
                                    step: step_number,
                                    first_seq: event.seq,
                                    start: None,
                                    end: None,
                                });
                            if event.kind == "step/start" {
                                step_draft.start = Some(event.clone());
                            } else {
                                step_draft.end = Some(event.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
            if event.kind == "step/end"
                && current_turn == explicit_turn
                && current_step == explicit_step
            {
                current_step = None;
            }
            if event.kind == "turn/end" && current_turn == explicit_turn {
                current_turn = None;
                current_step = None;
            }
        }

        let old_turns = self.timeline.turns.clone();
        let mut ordered: Vec<_> = turns.into_values().collect();
        ordered.sort_by(|left, right| compare_seq(left.first_seq, right.first_seq));
        let mut next_turns = BTreeMap::new();
        for draft in &ordered {
            let previous_turn = old_turns.get(&draft.turn);
            let mut steps: Vec<_> = draft.steps.values().collect();
            steps.sort_by(|left, right| compare_seq(left.first_seq, right.first_seq));
            let steps = steps
                .into_iter()
                .map(|step| StepLocation {
                    turn: step.turn,
                    step: step.step,
                    start: step.start.clone(),
                    end: step.end.clone(),
                    status: if step.end.is_some() {
                        LocationStatus::Closed
                    } else if step.start.is_some() {
                        LocationStatus::Open
                    } else {
                        LocationStatus::Unknown
                    },
                    data: previous_turn
                        .and_then(|turn| {
                            turn.steps
                                .iter()
                                .find(|candidate| candidate.step == step.step)
                        })
                        .map(|step| step.data.clone())
                        .unwrap_or_default(),
                })
                .collect();
            next_turns.insert(
                draft.turn,
                TurnLocation {
                    turn: draft.turn,
                    start: draft.start.clone(),
                    end: draft.end.clone(),
                    status: if draft.end.is_some() {
                        LocationStatus::Closed
                    } else if draft.start.is_some() {
                        LocationStatus::Open
                    } else {
                        LocationStatus::Unknown
                    },
                    steps,
                    data: previous_turn
                        .map(|turn| turn.data.clone())
                        .unwrap_or_default(),
                },
            );
        }
        let turn_order: Vec<u64> = ordered.iter().map(|draft| draft.turn).collect();
        for turn in turn_order.iter().chain(old_turns.keys()) {
            if old_turns.get(turn) != next_turns.get(turn) {
                self.changed_turns.insert(*turn);
            }
        }
        self.timeline = ConversationTimelineSnapshot {
            turn_order,
            turns: next_turns,
        };
        self.coordinates = coordinates;
        self.seqs_by_turn.clear();
        for entry in entries {
            let event = entry.event_ref();
            if let Some((Some(turn), _)) = self.coordinates.get(&seq_key(event.seq)) {
                self.seqs_by_turn
                    .entry(*turn)
                    .or_default()
                    .insert(seq_key(event.seq));
            }
            let location = self.resolve(seq_key(event.seq));
            self.locations.insert(seq_key(event.seq), location);
        }
        self.current_turn = current_turn;
        self.current_step = current_step;

        let mut changed = BTreeSet::new();
        for entry in entries {
            let event = entry.event_ref();
            if !same_location(
                previous_locations.get(&seq_key(event.seq)),
                self.locations.get(&seq_key(event.seq)),
            ) {
                changed.insert(seq_key(event.seq));
            }
        }
        changed
    }

    /// Index one non-boundary tail event without scanning the window.
    pub fn append_non_boundary(&mut self, event: &SessionEventLike) {
        let (session, explicit_turn, explicit_step) = payload_coordinates(event);
        if session {
            self.coordinates.insert(seq_key(event.seq), (None, None));
            self.locations
                .insert(seq_key(event.seq), ConversationLocation::Session);
            return;
        }
        if let Some(turn) = explicit_turn {
            if self.current_turn != Some(turn) {
                self.current_step = None;
            }
            self.current_turn = Some(turn);
            if explicit_step.is_some() {
                self.current_step = explicit_step;
            }
        }
        let turn = explicit_turn.or(self.current_turn);
        let step = explicit_step.or(if turn == self.current_turn {
            self.current_step
        } else {
            None
        });
        self.coordinates.insert(seq_key(event.seq), (turn, step));
        if let Some(turn) = turn {
            self.seqs_by_turn
                .entry(turn)
                .or_default()
                .insert(seq_key(event.seq));
        }
        let location = self.resolve(seq_key(event.seq));
        self.locations.insert(seq_key(event.seq), location);
    }

    /// Append one boundary by rebuilding only the owning turn where practical.
    pub fn append_boundary(&mut self, event: &SessionEventLike) -> Result<BTreeSet<u64>, String> {
        if !is_location_boundary(&event.kind) {
            return Err(format!(
                "conversation Location boundary expected, received {}",
                event.kind
            ));
        }
        // Boundary topology is comparatively rare and correctness matters more
        // than incremental indexing here.  The assembler owns the full window
        // and invokes `rebuild` after structural appends when exact identity is
        // required; this direct index path still preserves the documented
        // current-coordinate semantics for standalone consumers.
        self.append_non_boundary(event);
        let (session, turn, step) = payload_coordinates(event);
        let _ = session;
        match event.kind.as_str() {
            "turn/start" => {
                self.current_turn = turn;
                self.current_step = None;
            }
            "step/start" => {
                self.current_turn = turn;
                self.current_step = step;
            }
            "step/end" if self.current_turn == turn && self.current_step == step => {
                self.current_step = None;
            }
            "turn/end" if self.current_turn == turn => {
                self.current_turn = None;
                self.current_step = None;
            }
            _ => {}
        }
        Ok(BTreeSet::from([seq_key(event.seq)]))
    }

    pub fn remove_assistant_transients(&mut self, events: &[SessionEventLike]) {
        for event in events {
            if let Some((Some(turn), _)) = self.coordinates.get(&seq_key(event.seq)) {
                if let Some(seqs) = self.seqs_by_turn.get_mut(turn) {
                    seqs.remove(&seq_key(event.seq));
                    if seqs.is_empty() {
                        self.seqs_by_turn.remove(turn);
                    }
                }
            }
            self.coordinates.remove(&seq_key(event.seq));
            self.locations.remove(&seq_key(event.seq));
        }
    }

    pub fn insert_assistant_settlement(&mut self, event: &SessionEventLike) {
        self.append_non_boundary(event);
    }

    /// Publish committed location-data changes.  Rust snapshots are cloned at
    /// the commit point, so keyed-source notification is performed by the
    /// assembler's view publication rather than a second store here.
    pub fn publish_data(&mut self) {}

    fn resolve(&self, key: u64) -> ConversationLocation {
        let Some((Some(turn_number), step_number)) = self.coordinates.get(&key).copied() else {
            return ConversationLocation::Session;
        };
        let Some(turn) = self.timeline.turns.get(&turn_number) else {
            return ConversationLocation::Unresolved;
        };
        let Some(step_number) = step_number else {
            return ConversationLocation::Turn {
                turn: Box::new(turn.clone()),
            };
        };
        if let Some(step) = turn.steps.iter().find(|step| step.step == step_number) {
            ConversationLocation::Step {
                turn: Box::new(turn.clone()),
                step: Box::new(step.clone()),
            }
        } else {
            ConversationLocation::Turn {
                turn: Box::new(turn.clone()),
            }
        }
    }
}

/// One context's previous and next location-data publication.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationLocationDataChange {
    pub owner: String,
    pub previous: Option<ConversationLocationData>,
    pub next: Option<ConversationLocationData>,
}

/// One event accepted by a definition, with lifecycle role and resolved location.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationMatch {
    pub event: SessionEventLike,
    pub role: ConversationMatchRole,
    pub location: ConversationLocation,
}

pub type ConversationStartMatch = ConversationMatch;

/// Existing node identity used by grouping definitions.
pub type NodeKey = String;
/// Definition-local group identity within one session and target.
pub type GroupKey = String;

/// One whole node or a renderer-owned part of that node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeReference {
    pub key: NodeKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_part: Option<String>,
}

/// The two supported root rendering positions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RenderEntry {
    Node {
        key: NodeKey,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group_part: Option<String>,
    },
    Group {
        key: GroupKey,
    },
}

impl RenderEntry {
    fn node_reference(&self) -> Option<NodeReference> {
        match self {
            Self::Node { key, group_part } => Some(NodeReference {
                key: key.clone(),
                group_part: group_part.clone(),
            }),
            Self::Group { .. } => None,
        }
    }
}

/// Immutable group data and its ordered, non-nested node references.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupSnapshot {
    pub key: GroupKey,
    pub data: Value,
    pub members: Vec<NodeReference>,
}

/// Group operation for one atomic grouping update.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum GroupOperation {
    Replace {
        snapshots: Vec<GroupSnapshot>,
    },
    Apply {
        upserts: Vec<GroupSnapshot>,
        removes: Vec<GroupKey>,
    },
}

/// One atomic grouping update. Replacement input requires entries plus a
/// complete group replacement; apply input may omit entries to preserve root.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries: Option<Vec<RenderEntry>>,
    pub groups: GroupOperation,
}

/// Target-processed node values before and after one update.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeChange {
    pub previous: Option<ConversationViewNode>,
    pub current: ConversationViewNode,
}

/// Owning turn and immediate neighbours in visible target order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupNodePosition {
    pub turn: Option<u64>,
    pub previous: Option<NodeKey>,
    pub next: Option<NodeKey>,
}

/// Owned target-local grouping input.  TypeScript exposes synchronous readers
/// whose lifetime is one update call; the native form materializes the same
/// facts before invoking the definition, making the lifetime explicit.
#[derive(Clone, Debug)]
pub struct ConversationGroupInput {
    pub replacing: bool,
    pub order: Vec<NodeKey>,
    pub nodes: BTreeMap<NodeKey, ConversationViewNode>,
    pub timeline: ConversationTimelineSnapshot,
    pub changes: Vec<NodeChange>,
    pub changed_turns: Vec<u64>,
    pub changed_turn_orders: Vec<u64>,
}

impl ConversationGroupInput {
    pub fn read_node(&self, key: &NodeKey) -> Option<&ConversationViewNode> {
        self.nodes.get(key)
    }

    pub fn read_turn(&self, turn: u64) -> Vec<NodeKey> {
        self.order
            .iter()
            .filter(|key| {
                self.nodes
                    .get(*key)
                    .and_then(|node| node.data.get("turn"))
                    .and_then(Value::as_u64)
                    == Some(turn)
            })
            .cloned()
            .collect()
    }

    pub fn read_position(&self, key: &NodeKey) -> Option<GroupNodePosition> {
        let index = self.order.iter().position(|candidate| candidate == key)?;
        let node = self.nodes.get(key)?;
        Some(GroupNodePosition {
            turn: node.data.get("turn").and_then(Value::as_u64),
            previous: index
                .checked_sub(1)
                .and_then(|at| self.order.get(at).cloned()),
            next: self.order.get(index + 1).cloned(),
        })
    }
}

/// Business grouping rules, driven after the target builder installs nodes.
pub trait ConversationGroupDefinition {
    fn kind(&self) -> &str;
    fn target(&self) -> &str;
    fn create(&self) -> Value;
    fn update(&self, state: Value, input: &ConversationGroupInput) -> Result<Value, String>;
    fn build_groups(&self, state: &Value) -> Result<Option<GroupUpdate>, String>;
}

/// Registered grouping rules consumed by the assembler.
pub trait ConversationGroupDefinitions {
    fn entries(&self) -> Vec<Rc<dyn ConversationGroupDefinition>>;
    fn for_target(&self, target: &str) -> Option<Rc<dyn ConversationGroupDefinition>>;
}

/// Empty grouping registry used by the ordinary constructor.
pub struct NoConversationGroups;
impl ConversationGroupDefinitions for NoConversationGroups {
    fn entries(&self) -> Vec<Rc<dyn ConversationGroupDefinition>> {
        Vec::new()
    }
    fn for_target(&self, _target: &str) -> Option<Rc<dyn ConversationGroupDefinition>> {
        None
    }
}

/// Validated keyed group publication state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConversationGroupedView {
    pub entries: Vec<RenderEntry>,
    pub groups: BTreeMap<GroupKey, GroupSnapshot>,
}

impl ConversationGroupedView {
    pub fn group(&self, key: &GroupKey) -> Option<&GroupSnapshot> {
        self.groups.get(key)
    }

    /// Validate and install one atomic update. Group removal never deletes
    /// source nodes; node existence is checked through the current target input.
    pub fn prepare_and_install(
        &mut self,
        update: GroupUpdate,
        input: &ConversationGroupInput,
    ) -> Result<(), String> {
        let mut entries = update
            .entries
            .clone()
            .unwrap_or_else(|| self.entries.clone());
        let mut groups = self.groups.clone();
        match update.groups {
            GroupOperation::Replace { snapshots } => {
                let mut next = BTreeMap::new();
                for snapshot in snapshots {
                    if next.insert(snapshot.key.clone(), snapshot).is_some() {
                        return Err("conversation group has duplicate upserts".into());
                    }
                }
                groups = next;
            }
            GroupOperation::Apply { upserts, removes } => {
                let mut upsert_keys = HashSet::new();
                for snapshot in upserts {
                    if !upsert_keys.insert(snapshot.key.clone()) {
                        return Err(format!(
                            "conversation group \"{}\" has duplicate upserts",
                            snapshot.key
                        ));
                    }
                    groups.insert(snapshot.key.clone(), snapshot);
                }
                for key in removes {
                    if upsert_keys.contains(&key) {
                        return Err(format!(
                            "conversation group \"{}\" cannot be upserted and removed together",
                            key
                        ));
                    }
                    if groups.remove(&key).is_none() {
                        return Err(format!(
                            "conversation group \"{}\" cannot be removed because it is absent",
                            key
                        ));
                    }
                }
            }
        }
        let mut referenced_groups = HashSet::new();
        let mut placements: HashMap<NodeKey, HashSet<Option<String>>> = HashMap::new();
        for entry in &entries {
            match entry {
                RenderEntry::Group { key } => {
                    if !groups.contains_key(key) {
                        return Err(format!(
                            "conversation root references missing group \"{}\"",
                            key
                        ));
                    }
                    if !referenced_groups.insert(key.clone()) {
                        return Err(format!(
                            "conversation group \"{}\" has duplicate root references",
                            key
                        ));
                    }
                }
                RenderEntry::Node { .. } => {}
            }
            if let Some(reference) = entry.node_reference() {
                if input.read_node(&reference.key).is_none() {
                    return Err(format!(
                        "conversation group references missing node \"{}\"",
                        reference.key
                    ));
                }
                if !placements
                    .entry(reference.key.clone())
                    .or_default()
                    .insert(reference.group_part.clone())
                {
                    return Err(format!(
                        "conversation node \"{}\" has overlapping rendering positions",
                        reference.key
                    ));
                }
            }
        }
        for (key, snapshot) in &groups {
            if !referenced_groups.contains(key) {
                return Err(format!(
                    "conversation group \"{}\" has no root reference",
                    key
                ));
            }
            for member in &snapshot.members {
                if input.read_node(&member.key).is_none() {
                    return Err(format!(
                        "conversation group references missing node \"{}\"",
                        member.key
                    ));
                }
                if !placements
                    .entry(member.key.clone())
                    .or_default()
                    .insert(member.group_part.clone())
                {
                    return Err(format!(
                        "conversation node \"{}\" has overlapping rendering positions",
                        member.key
                    ));
                }
            }
        }
        self.entries = std::mem::take(&mut entries);
        self.groups = groups;
        Ok(())
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.groups.clear();
    }
}

/// Target-neutral identity returned by a business definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConversationViewNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub data: Value,
}

/// Immutable public view of an assembled business context.
#[derive(Clone)]
pub struct ConversationNodeContext {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub matches: Vec<ConversationMatch>,
    pub start: Option<ConversationStartMatch>,
    pub state: Option<Value>,
    pub current: Rc<RefCell<HashMap<String, Option<ConversationViewNode>>>>,
}

/// Read-only predecessor returned to a definition's start function.
#[derive(Clone, Debug)]
pub struct ConversationPreviousContext {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub start_seq: EventSeq,
    pub state: Value,
    pub matches: Vec<ConversationMatch>,
}

/// Strictly backward context lookup available while start is evaluated.
#[derive(Clone)]
pub struct ConversationContextReader {
    contexts_by_kind: HashMap<String, Vec<Rc<RefCell<InternalContext>>>>,
    before_seq: EventSeq,
    pub(crate) dependencies: Rc<RefCell<HashMap<String, Dependency>>>,
    has_more: bool,
}

impl ConversationContextReader {
    pub fn previous(&self, kind: &str) -> Option<ConversationPreviousContext> {
        let predecessor = previous_context_in(&self.contexts_by_kind, kind, self.before_seq);
        {
            let mut dependencies = self.dependencies.borrow_mut();
            dependencies.insert(
                kind.to_owned(),
                Dependency {
                    kind: kind.to_owned(),
                    key: predecessor
                        .as_ref()
                        .map(|context| context.borrow().key.clone()),
                    revision: predecessor
                        .as_ref()
                        .map(|context| context.borrow().revision),
                    window_gap: predecessor.is_none() && self.has_more,
                },
            );
        }
        let predecessor = predecessor?;
        let context = predecessor.borrow();
        let state = context.state.clone()?;
        let start_seq = context.start_seq?;
        Some(ConversationPreviousContext {
            key: context.key.clone(),
            kind: context.kind.clone(),
            id: context.id.clone(),
            start_seq,
            state,
            matches: context.matches.clone(),
        })
    }
}

/// Business event-to-node state machine.  Implementations are session-local
/// and synchronous, exactly as in the TypeScript engine.
pub trait ConversationNodeDefinition {
    fn kind(&self) -> &str;
    fn target(&self) -> Option<&str> {
        None
    }
    fn matches(&self, event: &SessionEventLike) -> Option<ConversationMatchResult>;
    fn start(
        &self,
        context: &ConversationNodeContext,
        start: &ConversationStartMatch,
        reader: &ConversationContextReader,
    ) -> Result<Value, String>;
    fn update(
        &self,
        context: &ConversationNodeContext,
        update: &ConversationMatch,
    ) -> Result<Value, String>;
    fn publication(&self, _match_: &ConversationMatch) -> ConversationPublication {
        ConversationPublication::Immediate
    }
    fn build_location_data(
        &self,
        _context: &ConversationNodeContext,
        _scope: ConversationLocationDataScope,
        _previous: Option<&ConversationLocationData>,
    ) -> Result<Option<ConversationLocationData>, String> {
        Ok(None)
    }
    fn build_view_node(
        &self,
        _context: &ConversationNodeContext,
    ) -> Result<Option<ConversationViewNode>, String> {
        Ok(None)
    }
}

/// Location data publication phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationLocationDataScope {
    Step,
    Turn,
}

const LOCATION_DATA_SCOPES: [ConversationLocationDataScope; 2] = [
    ConversationLocationDataScope::Step,
    ConversationLocationDataScope::Turn,
];

/// Incremental builder for one view target.
pub trait ConversationViewBuilder {
    fn replace(
        &mut self,
        nodes: &[ConversationViewNode],
        timeline: &ConversationTimelineSnapshot,
        changed_turns: &[u64],
    ) -> Result<Value, String>;
    fn apply(
        &mut self,
        upserts: &[ConversationViewNode],
        timeline: &ConversationTimelineSnapshot,
        changed_turns: &[u64],
    ) -> Result<Value, String>;
    /// Latest target-processed node input; required only for a grouped target.
    fn group_input(&self) -> Option<ConversationGroupInput> {
        None
    }
    fn publish(&mut self) {}
}

/// Registry contribution creating an isolated builder per Session.
pub trait ConversationViewDefinition {
    fn target(&self) -> &str;
    fn create(&self) -> Box<dyn ConversationViewBuilder>;
    fn is_active(&self, _snapshot: &Value) -> bool {
        false
    }
}

/// Event registry subset consumed by the assembler.
pub trait ConversationEventDefinitions {
    fn entries(&self) -> Vec<Rc<dyn ConversationNodeDefinition>>;
    fn fallback_entry(&self) -> Option<Rc<dyn ConversationNodeDefinition>> {
        None
    }
}

/// View registry subset consumed by the assembler.
pub trait ConversationViewDefinitions {
    fn entries(&self) -> Vec<Rc<dyn ConversationViewDefinition>>;
}

/// In-memory registry useful for embedding and tests.
pub struct StaticConversationDefinitions {
    pub events: Vec<Rc<dyn ConversationNodeDefinition>>,
    pub fallback: Option<Rc<dyn ConversationNodeDefinition>>,
    pub views: Vec<Rc<dyn ConversationViewDefinition>>,
}

impl ConversationEventDefinitions for StaticConversationDefinitions {
    fn entries(&self) -> Vec<Rc<dyn ConversationNodeDefinition>> {
        self.events.clone()
    }

    fn fallback_entry(&self) -> Option<Rc<dyn ConversationNodeDefinition>> {
        self.fallback.clone()
    }
}

impl ConversationViewDefinitions for StaticConversationDefinitions {
    fn entries(&self) -> Vec<Rc<dyn ConversationViewDefinition>> {
        self.views.clone()
    }
}

/// Error produced by incremental assembly.  `rebuilt` mirrors the public TS
/// error contract: true means every active view already shows a full rebuild.
#[derive(Debug)]
pub struct ConversationUpdateError {
    pub rebuilt: bool,
    pub cause: String,
    pub recovery_cause: Option<String>,
}

impl fmt::Display for ConversationUpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.rebuilt {
            write!(
                f,
                "conversation update failed; the loaded window was rebuilt: {}",
                self.cause
            )
        } else {
            write!(
                f,
                "conversation update failed, and rebuilding the loaded window also failed: {}",
                self.cause
            )
        }
    }
}

impl std::error::Error for ConversationUpdateError {}

#[derive(Debug)]
struct Dependency {
    kind: String,
    key: Option<String>,
    revision: Option<u64>,
    window_gap: bool,
}

struct InternalContext {
    key: String,
    kind: String,
    id: String,
    definition: Rc<dyn ConversationNodeDefinition>,
    start_seq: Option<EventSeq>,
    start: Option<ConversationStartMatch>,
    matches: Vec<ConversationMatch>,
    state: Option<Value>,
    revision: u64,
    current: Rc<RefCell<HashMap<String, Option<ConversationViewNode>>>>,
    location_data: HashMap<ConversationLocationDataScope, Option<ConversationLocationData>>,
    dependencies: HashMap<String, Dependency>,
}

impl InternalContext {
    fn snapshot(&self) -> ConversationNodeContext {
        ConversationNodeContext {
            key: self.key.clone(),
            kind: self.kind.clone(),
            id: self.id.clone(),
            matches: self.matches.clone(),
            start: self.start.clone(),
            state: self.state.clone(),
            current: Rc::clone(&self.current),
        }
    }
}

impl Clone for Dependency {
    fn clone(&self) -> Self {
        Self {
            kind: self.kind.clone(),
            key: self.key.clone(),
            revision: self.revision,
            window_gap: self.window_gap,
        }
    }
}

struct ViewState {
    target: String,
    definition: Rc<dyn ConversationViewDefinition>,
    group_definition: Option<Rc<dyn ConversationGroupDefinition>>,
    builder: Option<Box<dyn ConversationViewBuilder>>,
    snapshot: Option<Value>,
}

/// Stable collision-free key for one definition-local identity.
pub fn conversation_context_key(kind: &str, id: &str) -> String {
    format!(
        "{}:{kind}{id}",
        kind.chars().map(char::len_utf16).sum::<usize>()
    )
}

fn is_location_boundary(kind: &str) -> bool {
    matches!(kind, "turn/start" | "turn/end" | "step/start" | "step/end")
}

fn insertion_index(contexts: &[Rc<RefCell<InternalContext>>], seq: EventSeq) -> usize {
    let mut low = 0usize;
    let mut high = contexts.len();
    while low < high {
        let middle = low + (high - low) / 2;
        let candidate_seq = contexts[middle].borrow().start_seq.unwrap_or(f64::INFINITY);
        if candidate_seq < seq {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

fn previous_context_in(
    contexts_by_kind: &HashMap<String, Vec<Rc<RefCell<InternalContext>>>>,
    kind: &str,
    before_seq: EventSeq,
) -> Option<Rc<RefCell<InternalContext>>> {
    let candidates = contexts_by_kind.get(kind)?;
    let index_before = insertion_index(candidates, before_seq);
    (0..index_before).rev().find_map(|index| {
        let candidate = Rc::clone(&candidates[index]);
        if candidate.borrow().state.is_some() {
            Some(candidate)
        } else {
            None
        }
    })
}

fn merge_matches(
    key: &str,
    additions: &[ConversationMatch],
    existing: &[ConversationMatch],
) -> Result<Vec<ConversationMatch>, String> {
    let mut merged = Vec::with_capacity(additions.len() + existing.len());
    let mut added = 0usize;
    let mut current = 0usize;
    while added < additions.len() || current < existing.len() {
        match (additions.get(added), existing.get(current)) {
            (Some(left), Some(right)) if left.event.seq == right.event.seq => {
                return Err(format!(
                    "conversation Context {key} received duplicate Match {}",
                    left.event.seq
                ));
            }
            (Some(left), Some(right)) if left.event.seq < right.event.seq => {
                merged.push(left.clone());
                added += 1;
            }
            (Some(left), None) => {
                merged.push(left.clone());
                added += 1;
            }
            (_, Some(right)) => {
                merged.push(right.clone());
                current += 1;
            }
            (None, None) => break,
        }
    }
    Ok(merged)
}

fn require_state(
    definition: &dyn ConversationNodeDefinition,
    phase: &str,
    state: Option<Value>,
) -> Result<Value, String> {
    state.ok_or_else(|| {
        format!(
            "conversation Definition \"{}\" returned undefined from {phase}()",
            definition.kind()
        )
    })
}

/// Session-owned incremental engine that assembles business contexts from a
/// contiguous event window and materializes registered view snapshots.
pub struct ConversationNodeAssembler {
    event_definitions: Rc<dyn ConversationEventDefinitions>,
    view_definitions: Rc<dyn ConversationViewDefinitions>,
    group_definitions: Rc<dyn ConversationGroupDefinitions>,
    contexts: HashMap<String, Rc<RefCell<InternalContext>>>,
    contexts_by_kind: HashMap<String, Vec<Rc<RefCell<InternalContext>>>>,
    contexts_by_seq: HashMap<u64, Vec<Rc<RefCell<InternalContext>>>>,
    contexts_by_target: HashMap<String, Vec<Rc<RefCell<InternalContext>>>>,
    inputs: BTreeMap<u64, SessionEventLikeEntry>,
    location_index: ConversationLocationIndex,
    dirty: HashSet<String>,
    dirty_by_target: HashMap<String, HashSet<String>>,
    revised: HashSet<String>,
    views: HashMap<String, ViewState>,
    groups: HashMap<
        String,
        (
            Rc<dyn ConversationGroupDefinition>,
            Value,
            ConversationGroupedView,
        ),
    >,
    active_targets: HashSet<String>,
    has_more: bool,
    rebuild_pending: bool,
    replace_pending: bool,
    timeline_dirty: bool,
}

impl ConversationNodeAssembler {
    pub fn new(
        event_definitions: Rc<dyn ConversationEventDefinitions>,
        view_definitions: Rc<dyn ConversationViewDefinitions>,
    ) -> Self {
        Self::with_group_definitions(
            event_definitions,
            view_definitions,
            Rc::new(NoConversationGroups),
        )
    }

    /// Construct with registered grouping rules, independent of presentation modes.
    pub fn with_group_definitions(
        event_definitions: Rc<dyn ConversationEventDefinitions>,
        view_definitions: Rc<dyn ConversationViewDefinitions>,
        group_definitions: Rc<dyn ConversationGroupDefinitions>,
    ) -> Self {
        let mut assembler = Self {
            event_definitions,
            view_definitions,
            group_definitions,
            contexts: HashMap::new(),
            contexts_by_kind: HashMap::new(),
            contexts_by_seq: HashMap::new(),
            contexts_by_target: HashMap::new(),
            inputs: BTreeMap::new(),
            location_index: ConversationLocationIndex::new(),
            dirty: HashSet::new(),
            dirty_by_target: HashMap::new(),
            revised: HashSet::new(),
            views: HashMap::new(),
            groups: HashMap::new(),
            active_targets: HashSet::new(),
            has_more: false,
            rebuild_pending: false,
            replace_pending: true,
            timeline_dirty: true,
        };
        assembler.reset_view_builders();
        assembler
    }

    /// Latest open turn whose start is loaded.
    pub fn open_turn(&self) -> Option<u64> {
        let latest = self.location_index.timeline.turn_order.last()?;
        let turn = self.location_index.timeline.turns.get(latest)?;
        (turn.status == LocationStatus::Open && turn.start.is_some()).then_some(turn.turn)
    }

    /// Replace the complete loaded window after open, resync, or gap repair.
    pub fn replace_window(
        &mut self,
        entries: &[SessionEventLikeEntry],
        has_more: bool,
    ) -> Result<ConversationPublication, String> {
        self.contexts.clear();
        self.contexts_by_kind.clear();
        self.contexts_by_seq.clear();
        self.contexts_by_target.clear();
        self.inputs.clear();
        self.dirty.clear();
        self.dirty_by_target.clear();
        self.revised.clear();
        self.has_more = has_more;
        let mut sorted = entries.to_vec();
        sorted.sort_by(|left, right| compare_seq(left.event_ref().seq, right.event_ref().seq));
        for entry in &sorted {
            self.inputs
                .insert(seq_key(entry.event_ref().seq), entry.clone());
        }
        self.location_index.rebuild(&sorted);
        self.timeline_dirty = true;
        let mut publication = ConversationPublication::None;
        for entry in sorted {
            publication = publication.maximum(self.match_input(&entry)?);
        }
        self.replay_dependencies()?;
        self.revised.clear();
        for key in self.contexts.keys().cloned().collect::<Vec<_>>() {
            self.mark_dirty(&key);
        }
        self.replace_pending = true;
        Ok(ConversationPublication::Immediate)
    }

    /// Add one contiguous live tail event.
    pub fn append(
        &mut self,
        record: SessionEventLikeEntry,
    ) -> Result<ConversationPublication, String> {
        let event = record.event_ref().clone();
        if self.inputs.contains_key(&seq_key(event.seq)) {
            return Ok(ConversationPublication::None);
        }
        self.revised.clear();
        self.inputs.insert(seq_key(event.seq), record.clone());
        let mut publication = ConversationPublication::None;
        if event.kind != "assistant/live-chunk" && is_location_boundary(&event.kind) {
            let entries = self.sorted_inputs();
            let changed = self.location_index.rebuild(&entries);
            self.timeline_dirty = true;
            publication = ConversationPublication::Immediate;
            let affected = self.refresh_match_locations(&changed);
            self.replay_contexts(affected)?;
            if !changed.is_empty() {
                publication = ConversationPublication::Immediate;
            }
        } else {
            self.location_index.append_non_boundary(&event);
        }
        publication = publication.maximum(self.match_input(&record)?);
        if self.replay_revised_dependents()? {
            publication = ConversationPublication::Immediate;
        }
        self.revised.clear();
        Ok(publication)
    }

    /// Retire transient matches of one assistant attempt and apply its durable settlement.
    pub fn settle_assistant(
        &mut self,
        attempt_id: &str,
        entry: Option<SessionEventLikeEntry>,
    ) -> Result<ConversationPublication, String> {
        self.revised.clear();
        let retired: Vec<SessionEventLikeEntry> = self
            .inputs
            .values()
            .filter(|candidate| {
                candidate.is_transient()
                    && candidate
                        .event_ref()
                        .data
                        .get("attemptId")
                        .and_then(Value::as_str)
                        == Some(attempt_id)
            })
            .cloned()
            .collect();
        let retired_seqs: HashSet<u64> = retired
            .iter()
            .map(|candidate| seq_key(candidate.event_ref().seq))
            .collect();
        let mut affected = HashSet::new();
        for seq in &retired_seqs {
            self.inputs.remove(seq);
            if let Some(contexts) = self.contexts_by_seq.get(seq) {
                for context in contexts {
                    affected.insert(context.borrow().key.clone());
                }
            }
            self.contexts_by_seq.remove(seq);
        }
        for key in &affected {
            if let Some(context) = self.contexts.get(key) {
                context
                    .borrow_mut()
                    .matches
                    .retain(|match_| !retired_seqs.contains(&seq_key(match_.event.seq)));
            }
        }
        self.location_index.remove_assistant_transients(
            &retired
                .iter()
                .map(|entry| entry.event_ref().clone())
                .collect::<Vec<_>>(),
        );
        let mut publication = if retired.is_empty() {
            ConversationPublication::None
        } else {
            ConversationPublication::Immediate
        };
        if let Some(entry) = entry {
            if !self.inputs.contains_key(&seq_key(entry.event_ref().seq)) {
                self.inputs
                    .insert(seq_key(entry.event_ref().seq), entry.clone());
                self.location_index
                    .insert_assistant_settlement(entry.event_ref());
                publication = publication.maximum(self.collect_input(&entry, &mut affected)?);
            }
        }
        self.replay_contexts(affected)?;
        if self.replay_revised_dependents()? {
            publication = ConversationPublication::Immediate;
        }
        self.revised.clear();
        Ok(publication)
    }

    /// Add an older page.  Matches are merged in seq order without discarding
    /// existing context identities.
    pub fn prepend(
        &mut self,
        entries: &[SessionEventLikeEntry],
        has_more: bool,
    ) -> Result<ConversationPublication, String> {
        self.revised.clear();
        let mut publication = ConversationPublication::None;
        let previous_has_more = self.has_more;
        let mut fresh: Vec<_> = entries
            .iter()
            .filter(|entry| !self.inputs.contains_key(&seq_key(entry.event_ref().seq)))
            .cloned()
            .collect();
        fresh.sort_by(|left, right| compare_seq(left.event_ref().seq, right.event_ref().seq));
        for entry in &fresh {
            self.inputs
                .insert(seq_key(entry.event_ref().seq), entry.clone());
        }
        self.has_more = has_more;
        let all = self.sorted_inputs();
        let changed_locations = self.location_index.rebuild(&all);
        if !changed_locations.is_empty() {
            self.timeline_dirty = true;
        }
        let mut affected = self.refresh_match_locations(&changed_locations);
        for entry in fresh {
            publication = publication.maximum(self.collect_input(&entry, &mut affected)?);
        }
        self.replay_contexts(affected)?;
        if (!self.revised.is_empty() || previous_has_more != has_more)
            && self.replay_dependencies()?
        {
            publication = ConversationPublication::Immediate;
        }
        if !changed_locations.is_empty() {
            publication = ConversationPublication::Immediate;
        }
        self.revised.clear();
        Ok(publication)
    }

    /// Rebuild against the current registry set.
    pub fn rebuild_registry(
        &mut self,
        entries: Option<Vec<SessionEventLikeEntry>>,
        has_more: Option<bool>,
    ) -> Result<ConversationPublication, String> {
        self.reset_view_builders();
        let entries = entries.unwrap_or_else(|| self.sorted_inputs());
        self.replace_window(&entries, has_more.unwrap_or(self.has_more))
    }

    /// Materialize dirty contexts and advance every active view builder.
    pub fn flush(&mut self) -> Result<bool, ConversationUpdateError> {
        if self.rebuild_pending {
            if let Err(error) = self.rebuild_window() {
                return Err(ConversationUpdateError {
                    rebuilt: false,
                    cause: error,
                    recovery_cause: None,
                });
            }
        }
        if !self.replace_pending && self.dirty.is_empty() && !self.timeline_dirty {
            return Ok(false);
        }
        if self.replace_pending {
            return self
                .flush_replacement()
                .map_err(|error| ConversationUpdateError {
                    rebuilt: false,
                    cause: error,
                    recovery_cause: None,
                });
        }
        match self.flush_incremental() {
            Ok(changed) => Ok(changed),
            Err(error) => {
                let recovery = self
                    .rebuild_window()
                    .and_then(|_| self.flush_replacement().map(|_| ()));
                match recovery {
                    Ok(()) => Err(ConversationUpdateError {
                        rebuilt: true,
                        cause: error,
                        recovery_cause: None,
                    }),
                    Err(recovery_error) => Err(ConversationUpdateError {
                        rebuilt: false,
                        cause: error,
                        recovery_cause: Some(recovery_error),
                    }),
                }
            }
        }
    }

    /// Add one target to the monotonic active set and materialize its snapshot.
    pub fn activate_target(&mut self, target: &str) -> Result<bool, ConversationUpdateError> {
        if self.active_targets.contains(target) {
            return Ok(false);
        }
        let published = self.flush()?;
        self.active_targets.insert(target.to_owned());
        if !self.views.contains_key(target) {
            return Ok(published);
        }
        self.replace_view(target)
            .map_err(|error| ConversationUpdateError {
                rebuilt: false,
                cause: error,
                recovery_cause: None,
            })?;
        self.publish_views(&[target.to_owned()]);
        Ok(true)
    }

    pub fn snapshot(&self, target: &str) -> Option<Value> {
        self.views
            .get(target)
            .and_then(|view| view.snapshot.clone())
    }

    pub fn get(&self, target: &str) -> Option<Value> {
        self.snapshot(target)
    }

    /// Read grouping for an activated target without activating another target.
    pub fn grouped(&self, target: &str) -> Option<&ConversationGroupedView> {
        self.groups.get(target).map(|(_, _, store)| store)
    }

    /// Targets whose definitions classify their latest snapshot as visible activity.
    pub fn activity_targets(&self) -> HashSet<String> {
        let mut active = HashSet::new();
        for target in &self.active_targets {
            if let Some(view) = self.views.get(target) {
                if let Some(snapshot) = &view.snapshot {
                    if view.definition.is_active(snapshot) {
                        active.insert(target.clone());
                    }
                }
            }
        }
        active
    }

    pub fn timeline(&self) -> ConversationTimelineSnapshot {
        self.location_index.snapshot()
    }

    fn sorted_inputs(&self) -> Vec<SessionEventLikeEntry> {
        self.inputs.values().cloned().collect()
    }

    fn reset_view_builders(&mut self) {
        self.views.clear();
        for definition in self.view_definitions.entries() {
            let target = definition.target().to_owned();
            self.views.insert(
                target.clone(),
                ViewState {
                    target: target.clone(),
                    group_definition: self.group_definitions.for_target(&target),
                    definition,
                    builder: None,
                    snapshot: None,
                },
            );
        }
        self.replace_pending = true;
    }

    fn match_input(
        &mut self,
        input: &SessionEventLikeEntry,
    ) -> Result<ConversationPublication, String> {
        let matches = self.dispatch_input(input)?;
        let mut publication = ConversationPublication::None;
        for (definition, result) in matches {
            let location = self.location_index.location_of(input.event_ref());
            let match_ = ConversationMatch {
                event: input.event_ref().clone(),
                role: result.role,
                location,
            };
            publication = publication.maximum(self.accept_match(definition, result.id, match_)?);
        }
        Ok(publication)
    }

    fn collect_input(
        &mut self,
        input: &SessionEventLikeEntry,
        affected: &mut HashSet<String>,
    ) -> Result<ConversationPublication, String> {
        let matches = self.dispatch_input(input)?;
        let mut publication = ConversationPublication::None;
        for (definition, result) in matches {
            let location = self.location_index.location_of(input.event_ref());
            let match_ = ConversationMatch {
                event: input.event_ref().clone(),
                role: result.role,
                location,
            };
            publication = publication.maximum(definition.publication(&match_));
            let key = conversation_context_key(definition.kind(), &result.id);
            self.add_pending_match(definition, result.id, match_, affected)?;
            let _ = key;
        }
        Ok(publication)
    }

    fn dispatch_input(
        &self,
        input: &SessionEventLikeEntry,
    ) -> Result<Vec<(Rc<dyn ConversationNodeDefinition>, ConversationMatchResult)>, String> {
        let event = input.event_ref();
        let mut matches = Vec::new();
        for definition in self.event_definitions.entries() {
            if let Some(result) = definition.matches(event) {
                matches.push((definition, result));
            }
        }
        let mut claims: HashMap<String, String> = HashMap::new();
        for (definition, result) in &matches {
            if !result.exclusive {
                continue;
            }
            let Some(target) = definition.target() else {
                return Err(format!(
                    "conversation Definition \"{}\" claims {} at seq {} without a target",
                    definition.kind(),
                    event.kind,
                    event.seq
                ));
            };
            if let Some(claimant) = claims.get(target) {
                return Err(format!(
                    "conversation Definitions \"{claimant}\" and \"{}\" both claim {} at seq {} on target \"{target}\"",
                    definition.kind(),
                    event.kind,
                    event.seq
                ));
            }
            claims.insert(target.to_owned(), definition.kind().to_owned());
        }
        let mut accepted = Vec::new();
        let mut targets = HashSet::new();
        for (definition, result) in matches {
            if let Some(target) = definition.target() {
                targets.insert(target.to_owned());
                if !result.exclusive && claims.contains_key(target) {
                    continue;
                }
            }
            accepted.push((definition, result));
        }
        if let Some(fallback) = self.event_definitions.fallback_entry() {
            if fallback
                .target()
                .is_some_and(|target| !targets.contains(target))
            {
                if let Some(result) = fallback.matches(event) {
                    accepted.push((fallback, result));
                }
            }
        }
        Ok(accepted)
    }

    fn create_context(
        &mut self,
        definition: Rc<dyn ConversationNodeDefinition>,
        id: String,
        key: String,
    ) -> Rc<RefCell<InternalContext>> {
        let context = Rc::new(RefCell::new(InternalContext {
            key: key.clone(),
            kind: definition.kind().to_owned(),
            id,
            definition: definition.clone(),
            start_seq: None,
            start: None,
            matches: Vec::new(),
            state: None,
            revision: 0,
            current: Rc::new(RefCell::new(HashMap::new())),
            location_data: HashMap::new(),
            dependencies: HashMap::new(),
        }));
        self.contexts.insert(key, Rc::clone(&context));
        if let Some(target) = definition.target() {
            self.contexts_by_target
                .entry(target.to_owned())
                .or_default()
                .push(Rc::clone(&context));
        }
        context
    }

    fn accept_match(
        &mut self,
        definition: Rc<dyn ConversationNodeDefinition>,
        id: String,
        match_: ConversationMatch,
    ) -> Result<ConversationPublication, String> {
        let key = conversation_context_key(definition.kind(), &id);
        let context = self
            .contexts
            .get(&key)
            .cloned()
            .unwrap_or_else(|| self.create_context(definition.clone(), id, key.clone()));
        {
            let mut inner = context.borrow_mut();
            let starting = match_.role == ConversationMatchRole::Start && inner.start.is_none();
            if inner
                .matches
                .last()
                .is_some_and(|previous| previous.event.seq >= match_.event.seq)
            {
                return Err(format!(
                    "conversation Context {key} received non-appended Match {}",
                    match_.event.seq
                ));
            }
            if starting && !inner.matches.is_empty() {
                return Err(format!(
                    "conversation Context {key} received an update before its start Match"
                ));
            }
            inner.matches.push(match_.clone());
            if starting {
                inner.start_seq = Some(match_.event.seq);
                inner.start = Some(match_.clone());
                drop(inner);
                self.index_started_context(&context);
            }
        }
        self.contexts_by_seq
            .entry(seq_key(match_.event.seq))
            .or_default()
            .push(Rc::clone(&context));
        if context.borrow().start.is_some() {
            self.replay_context(&context)?;
        } else if context.borrow().state.is_some() {
            let definition = context.borrow().definition.clone();
            let snapshot = context.borrow().snapshot();
            let state = definition.update(&snapshot, &match_)?;
            let state = require_state(&*definition, "update", Some(state))?;
            let mut inner = context.borrow_mut();
            inner.state = Some(state);
            inner.revision += 1;
            self.revised.insert(inner.key.clone());
        }
        let publication = {
            let inner = context.borrow();
            inner.definition.publication(&match_)
        };
        self.mark_dirty(&context.borrow().key.clone());
        Ok(publication)
    }

    fn add_pending_match(
        &mut self,
        definition: Rc<dyn ConversationNodeDefinition>,
        id: String,
        match_: ConversationMatch,
        affected: &mut HashSet<String>,
    ) -> Result<(), String> {
        let key = conversation_context_key(definition.kind(), &id);
        let context = self
            .contexts
            .get(&key)
            .cloned()
            .unwrap_or_else(|| self.create_context(definition, id, key.clone()));
        self.contexts_by_seq
            .entry(seq_key(match_.event.seq))
            .or_default()
            .push(Rc::clone(&context));
        let mut inner = context.borrow_mut();
        let additions = vec![match_];
        inner.matches = merge_matches(&inner.key, &additions, &inner.matches)?;
        let key = inner.key.clone();
        drop(inner);
        affected.insert(key.clone());
        self.mark_dirty(&key);
        Ok(())
    }

    fn index_started_context(&mut self, context: &Rc<RefCell<InternalContext>>) {
        let (kind, seq) = {
            let inner = context.borrow();
            (inner.kind.clone(), inner.start_seq)
        };
        let Some(seq) = seq else { return };
        let candidates = self.contexts_by_kind.entry(kind).or_default();
        let index = insertion_index(candidates, seq);
        if !candidates
            .iter()
            .any(|candidate| Rc::ptr_eq(candidate, context))
        {
            candidates.insert(index, Rc::clone(context));
        }
    }

    fn mark_dirty(&mut self, key: &str) {
        if !self.dirty.insert(key.to_owned()) {
            return;
        }
        let Some(context) = self.contexts.get(key) else {
            return;
        };
        let target = context.borrow().definition.target().map(str::to_owned);
        if let Some(target) = target {
            if self.active_targets.contains(&target) {
                self.dirty_by_target
                    .entry(target)
                    .or_default()
                    .insert(key.to_owned());
            }
        }
    }

    fn replay_contexts(&mut self, contexts: HashSet<String>) -> Result<(), String> {
        self.refresh_starts(&contexts);
        let mut ordered: Vec<_> = contexts
            .into_iter()
            .filter_map(|key| self.contexts.get(&key).cloned())
            .collect();
        ordered.sort_by(|left, right| {
            compare_seq(
                left.borrow().start_seq.unwrap_or(f64::INFINITY),
                right.borrow().start_seq.unwrap_or(f64::INFINITY),
            )
        });
        for context in ordered {
            if context.borrow().start.is_none() {
                let mut inner = context.borrow_mut();
                inner.state = None;
                inner.dependencies.clear();
                inner.revision += 1;
                let key = inner.key.clone();
                drop(inner);
                self.revised.insert(key.clone());
                self.mark_dirty(&key);
                continue;
            }
            self.replay_context(&context)?;
        }
        Ok(())
    }

    fn refresh_starts(&mut self, keys: &HashSet<String>) {
        for key in keys {
            let Some(context) = self.contexts.get(key).cloned() else {
                continue;
            };
            let mut inner = context.borrow_mut();
            let start = inner
                .matches
                .iter()
                .find(|match_| match_.role == ConversationMatchRole::Start)
                .cloned();
            if start != inner.start {
                inner.start_seq = start.as_ref().map(|match_| match_.event.seq);
                inner.start = start;
            }
            drop(inner);
            self.index_started_context(&context);
        }
    }

    fn replay_context(&mut self, context: &Rc<RefCell<InternalContext>>) -> Result<(), String> {
        let (definition, start, matches) = {
            let inner = context.borrow();
            (
                inner.definition.clone(),
                inner.start.clone(),
                inner.matches.clone(),
            )
        };
        let Some(start) = start else {
            context.borrow_mut().state = None;
            return Ok(());
        };
        if matches.first() != Some(&start) {
            return Err(format!(
                "conversation Context {} received an update before its start Match",
                context.borrow().key
            ));
        }
        let dependencies = Rc::new(RefCell::new(HashMap::new()));
        let reader = ConversationContextReader {
            contexts_by_kind: self.contexts_by_kind.clone(),
            before_seq: start.event.seq,
            dependencies: Rc::clone(&dependencies),
            has_more: self.has_more,
        };
        context.borrow_mut().state = None;
        let snapshot = context.borrow().snapshot();
        let state = definition.start(&snapshot, &start, &reader)?;
        let mut state = require_state(&*definition, "start", Some(state))?;
        {
            let mut inner = context.borrow_mut();
            inner.state = Some(state.clone());
            inner.dependencies = dependencies.borrow().clone();
        }
        for update in matches.iter().skip(1) {
            let snapshot = context.borrow().snapshot();
            state = definition.update(&snapshot, update)?;
            state = require_state(&*definition, "update", Some(state))?;
            context.borrow_mut().state = Some(state.clone());
        }
        let key = {
            let mut inner = context.borrow_mut();
            inner.revision += 1;
            inner.key.clone()
        };
        self.revised.insert(key.clone());
        self.mark_dirty(&key);
        Ok(())
    }

    fn replay_revised_dependents(&mut self) -> Result<bool, String> {
        // Dependency replay is conservative: every context whose predecessor
        // dependency resolution could have changed is replayed in seq order.
        if self.revised.is_empty() {
            return Ok(false);
        }
        let affected: HashSet<String> = self
            .contexts
            .iter()
            .filter(|(_, context)| {
                let inner = context.borrow();
                !inner.dependencies.is_empty() && !self.revised.contains(&inner.key)
            })
            .map(|(key, _)| key.clone())
            .collect();
        if affected.is_empty() {
            return Ok(false);
        }
        self.replay_contexts(affected)?;
        Ok(true)
    }

    fn replay_dependencies(&mut self) -> Result<bool, String> {
        let affected: HashSet<String> = self
            .contexts
            .iter()
            .filter(|(_, context)| !context.borrow().dependencies.is_empty())
            .map(|(key, _)| key.clone())
            .collect();
        if affected.is_empty() {
            return Ok(false);
        }
        self.replay_contexts(affected)?;
        Ok(true)
    }

    fn refresh_match_locations(&mut self, changed_seqs: &BTreeSet<u64>) -> HashSet<String> {
        let mut affected = HashSet::new();
        if changed_seqs.is_empty() {
            return affected;
        }
        for seq in changed_seqs {
            if let Some(contexts) = self.contexts_by_seq.get(seq) {
                for context in contexts {
                    affected.insert(context.borrow().key.clone());
                }
            }
        }
        for key in &affected {
            if let Some(context) = self.contexts.get(key) {
                let mut inner = context.borrow_mut();
                for match_ in &mut inner.matches {
                    if changed_seqs.contains(&seq_key(match_.event.seq)) {
                        match_.location = self.location_index.location_of(&match_.event);
                    }
                }
                inner.start = inner
                    .matches
                    .iter()
                    .find(|match_| match_.role == ConversationMatchRole::Start)
                    .cloned();
            }
        }
        affected
    }

    fn build_node(
        &self,
        context: &Rc<RefCell<InternalContext>>,
        target: &str,
    ) -> Result<Option<ConversationViewNode>, String> {
        let inner = context.borrow();
        if inner.definition.target() != Some(target) {
            return Ok(None);
        }
        let definition = inner.definition.clone();
        let snapshot = inner.snapshot();
        drop(inner);
        let Some(node) = definition.build_view_node(&snapshot)? else {
            return Ok(None);
        };
        if node.key != snapshot.key {
            return Err(format!(
                "conversation Definition \"{}\" returned unstable key \"{}\"; expected \"{}\"",
                snapshot.kind, node.key, snapshot.key
            ));
        }
        if node.target != target {
            return Err(format!(
                "conversation Definition \"{}\" returned target \"{}\" while building \"{target}\"",
                snapshot.kind, node.target
            ));
        }
        Ok(Some(node))
    }

    fn build_target_nodes(&self, target: &str) -> Result<Vec<ConversationViewNode>, String> {
        let mut nodes = Vec::new();
        for context in self
            .contexts_by_target
            .get(target)
            .cloned()
            .unwrap_or_default()
        {
            let node = self.build_node(&context, target)?;
            context
                .borrow()
                .current
                .borrow_mut()
                .insert(target.to_owned(), node.clone());
            if let Some(node) = node {
                nodes.push(node);
            }
        }
        Ok(nodes)
    }

    fn build_target_upserts(&self, target: &str) -> Result<Vec<ConversationViewNode>, String> {
        let mut upserts = Vec::new();
        let keys: Vec<String> = self
            .dirty_by_target
            .get(target)
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default();
        for key in keys {
            let Some(context) = self.contexts.get(&key).cloned() else {
                continue;
            };
            let previous = context
                .borrow()
                .current
                .borrow()
                .get(target)
                .cloned()
                .flatten();
            let node = self.build_node(&context, target)?;
            if node.is_none() && previous.is_some() {
                return Err(format!(
                    "conversation Definition \"{}\" withdrew materialized target \"{target}\"; return the same key with hidden visibility instead",
                    context.borrow().kind
                ));
            }
            context
                .borrow()
                .current
                .borrow_mut()
                .insert(target.to_owned(), node.clone());
            if let Some(node) = node {
                upserts.push(node);
            }
        }
        Ok(upserts)
    }

    fn replace_view(&mut self, target: &str) -> Result<(), String> {
        let nodes = self.build_target_nodes(target)?;
        self.update_view(target, true, nodes, &[])
    }

    fn update_view(
        &mut self,
        target: &str,
        replacing: bool,
        nodes: Vec<ConversationViewNode>,
        changed_turns: &[u64],
    ) -> Result<(), String> {
        let timeline = self.location_index.snapshot();
        let (group_definition, group_input) = {
            let Some(view) = self.views.get_mut(target) else {
                return Ok(());
            };
            if view.builder.is_none() {
                view.builder = Some(view.definition.create());
            }
            let builder = view.builder.as_mut().expect("builder created");
            view.snapshot = Some(if replacing {
                builder.replace(&nodes, &timeline, changed_turns)?
            } else {
                builder.apply(&nodes, &timeline, changed_turns)?
            });
            (view.group_definition.clone(), builder.group_input())
        };
        if let Some(definition) = group_definition {
            let Some(input) = group_input else {
                return Err(format!(
                    "conversation group target \"{}\" requires builder.group_input()",
                    target
                ));
            };
            let initial = !self.groups.contains_key(target);
            let (_, state, store) = self.groups.entry(target.to_owned()).or_insert_with(|| {
                (
                    definition.clone(),
                    definition.create(),
                    ConversationGroupedView::default(),
                )
            });
            *state = definition.update(state.clone(), &input)?;
            let change = definition.build_groups(state)?;
            let complete = change.as_ref().is_some_and(|change| {
                change.entries.is_some() && matches!(&change.groups, GroupOperation::Replace { .. })
            });
            if (initial || input.replacing) && !complete {
                return Err(format!(
                    "conversation group target \"{}\" requires complete grouping for replacement input",
                    target
                ));
            }
            if let Some(change) = change {
                store.prepare_and_install(change, &input)?;
            }
        }
        Ok(())
    }

    fn publish_views(&mut self, updated: &[String]) {
        for target in updated {
            if let Some(view) = self.views.get_mut(target) {
                if let Some(builder) = &mut view.builder {
                    builder.publish();
                }
            }
        }
        self.location_index.publish_data();
    }

    fn flush_replacement(&mut self) -> Result<bool, String> {
        self.replace_location_data()?;
        let changed_turns = self.location_index.take_changed_turns();
        let targets: Vec<String> = self.active_targets.iter().cloned().collect();
        let mut updated = Vec::new();
        for target in targets {
            if !self.views.contains_key(&target) {
                continue;
            }
            let nodes = self.build_target_nodes(&target)?;
            self.update_view(&target, true, nodes, &changed_turns)?;
            updated.push(target);
        }
        self.replace_pending = false;
        self.dirty.clear();
        self.dirty_by_target.clear();
        self.timeline_dirty = false;
        let changed = !updated.is_empty();
        self.publish_views(&updated);
        Ok(changed)
    }

    fn flush_incremental(&mut self) -> Result<bool, String> {
        if self.apply_dirty_location_data()? {
            self.timeline_dirty = true;
        }
        let changed_turns = self.location_index.take_changed_turns();
        let timeline_dirty = self.timeline_dirty;
        let targets: Vec<String> = self.active_targets.iter().cloned().collect();
        let mut updated = Vec::new();
        for target in targets {
            if !self.views.contains_key(&target) {
                continue;
            }
            let upserts = self.build_target_upserts(&target)?;
            if upserts.is_empty() && !timeline_dirty {
                continue;
            }
            self.update_view(&target, false, upserts, &changed_turns)?;
            updated.push(target);
        }
        self.dirty.clear();
        self.dirty_by_target.clear();
        self.timeline_dirty = false;
        let changed = !updated.is_empty();
        self.publish_views(&updated);
        Ok(changed)
    }

    fn rebuild_window(&mut self) -> Result<(), String> {
        self.rebuild_pending = true;
        let inputs = self.sorted_inputs();
        self.replace_window(&inputs, self.has_more)?;
        self.rebuild_pending = false;
        Ok(())
    }

    fn build_location_data(
        &self,
        context: &Rc<RefCell<InternalContext>>,
        scope: ConversationLocationDataScope,
        previous: Option<&ConversationLocationData>,
    ) -> Result<Option<ConversationLocationData>, String> {
        let inner = context.borrow();
        let definition = inner.definition.clone();
        let snapshot = inner.snapshot();
        drop(inner);
        let Some(data) = definition.build_location_data(&snapshot, scope, previous)? else {
            return Ok(None);
        };
        let scope_matches = matches!(
            (&data, scope),
            (
                ConversationLocationData::Step { .. },
                ConversationLocationDataScope::Step
            ) | (
                ConversationLocationData::Turn { .. },
                ConversationLocationDataScope::Turn
            )
        );
        if !scope_matches {
            return Err(format!(
                "conversation Definition \"{}\" published location data through the wrong scope",
                snapshot.kind
            ));
        }
        if data.key() != snapshot.kind {
            return Err(format!(
                "conversation Definition \"{}\" published Location data key \"{}\"; expected its owned kind",
                snapshot.kind,
                data.key()
            ));
        }
        Ok(Some(data))
    }

    fn replace_location_data(&mut self) -> Result<(), String> {
        let mut entries = Vec::new();
        for scope in LOCATION_DATA_SCOPES {
            for context in self.contexts.values().cloned() {
                let previous = context
                    .borrow()
                    .location_data
                    .get(&scope)
                    .cloned()
                    .flatten();
                let data = self.build_location_data(&context, scope, previous.as_ref())?;
                context
                    .borrow_mut()
                    .location_data
                    .insert(scope, data.clone());
                if let Some(data) = data {
                    entries.push((context.borrow().key.clone(), data));
                }
            }
            self.location_index.replace_data(&entries)?;
        }
        Ok(())
    }

    fn apply_dirty_location_data(&mut self) -> Result<bool, String> {
        let mut changed = false;
        for scope in LOCATION_DATA_SCOPES {
            let mut changes = Vec::new();
            for key in self.dirty.iter().cloned().collect::<Vec<_>>() {
                let Some(context) = self.contexts.get(&key).cloned() else {
                    continue;
                };
                let previous = context
                    .borrow()
                    .location_data
                    .get(&scope)
                    .cloned()
                    .flatten();
                let next = self.build_location_data(&context, scope, previous.as_ref())?;
                if previous == next {
                    continue;
                }
                context
                    .borrow_mut()
                    .location_data
                    .insert(scope, next.clone());
                changes.push(ConversationLocationDataChange {
                    owner: key,
                    previous,
                    next,
                });
            }
            changed = self.location_index.apply_data(&changes)? || changed;
        }
        Ok(changed)
    }
}

impl fmt::Debug for ConversationNodeAssembler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConversationNodeAssembler")
            .field("contexts", &self.contexts.len())
            .field("inputs", &self.inputs.len())
            .field("active_targets", &self.active_targets)
            .field("has_more", &self.has_more)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct CountDefinition;

    impl ConversationNodeDefinition for CountDefinition {
        fn kind(&self) -> &str {
            "count"
        }
        fn target(&self) -> Option<&str> {
            Some("test")
        }
        fn matches(&self, event: &SessionEventLike) -> Option<ConversationMatchResult> {
            event
                .kind
                .starts_with("count")
                .then(|| ConversationMatchResult {
                    id: "one".into(),
                    role: if event.seq == 1.0 {
                        ConversationMatchRole::Start
                    } else {
                        ConversationMatchRole::Update
                    },
                    exclusive: false,
                })
        }
        fn start(
            &self,
            _context: &ConversationNodeContext,
            _start: &ConversationStartMatch,
            _reader: &ConversationContextReader,
        ) -> Result<Value, String> {
            Ok(json!({"count": 0}))
        }
        fn update(
            &self,
            context: &ConversationNodeContext,
            _update: &ConversationMatch,
        ) -> Result<Value, String> {
            let count = context
                .state
                .as_ref()
                .and_then(|v| v.get("count"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            Ok(json!({"count": count + 1}))
        }
        fn build_view_node(
            &self,
            context: &ConversationNodeContext,
        ) -> Result<Option<ConversationViewNode>, String> {
            Ok(Some(ConversationViewNode {
                key: context.key.clone(),
                kind: context.kind.clone(),
                id: context.id.clone(),
                target: "test".into(),
                data: context.state.clone().unwrap_or(Value::Null),
            }))
        }
    }

    struct TestView;
    impl ConversationViewDefinition for TestView {
        fn target(&self) -> &str {
            "test"
        }
        fn create(&self) -> Box<dyn ConversationViewBuilder> {
            Box::new(TestBuilder::default())
        }
    }

    #[derive(Default)]
    struct TestBuilder {
        nodes: BTreeMap<String, ConversationViewNode>,
    }
    impl ConversationViewBuilder for TestBuilder {
        fn replace(
            &mut self,
            nodes: &[ConversationViewNode],
            _timeline: &ConversationTimelineSnapshot,
            _changed: &[u64],
        ) -> Result<Value, String> {
            self.nodes = nodes
                .iter()
                .map(|node| (node.key.clone(), node.clone()))
                .collect();
            Ok(json!(
                nodes
                    .iter()
                    .map(|node| node.data.clone())
                    .collect::<Vec<_>>()
            ))
        }
        fn apply(
            &mut self,
            upserts: &[ConversationViewNode],
            _timeline: &ConversationTimelineSnapshot,
            _changed: &[u64],
        ) -> Result<Value, String> {
            for node in upserts {
                self.nodes.insert(node.key.clone(), node.clone());
            }
            Ok(json!(
                self.nodes
                    .values()
                    .map(|node| node.data.clone())
                    .collect::<Vec<_>>()
            ))
        }
    }

    fn entry(seq: f64, kind: &str) -> SessionEventLikeEntry {
        SessionEventLikeEntry::event(SessionEventLike::new(kind, seq, json!({})))
    }

    #[test]
    fn assembles_incremental_counts() {
        let statics = Rc::new(StaticConversationDefinitions {
            events: vec![Rc::new(CountDefinition)],
            fallback: None,
            views: vec![Rc::new(TestView)],
        });
        let mut assembler = ConversationNodeAssembler::new(statics.clone(), statics);
        assembler
            .replace_window(&[entry(1.0, "count/start")], false)
            .unwrap();
        assembler.activate_target("test").unwrap();
        assembler.append(entry(2.0, "count/update")).unwrap();
        assembler.flush().unwrap();
        assert_eq!(assembler.snapshot("test"), Some(json!([{"count": 1}])));
    }

    #[test]
    fn context_key_is_collision_free_length_prefix() {
        assert_eq!(conversation_context_key("ab", "c"), "2:abc");
    }
}
