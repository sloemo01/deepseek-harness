//! Target-neutral conversation framework values mirrored from `ui-conversation`.
//!
//! The owning conversation-engine lane is independent. These immutable values are
//! deliberately limited to the contracts Chat's business definitions consume; no
//! mutable engine or service singleton is recreated here.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Sortable sequence coordinate. Session event seqs are integers, while Chat
/// intentionally uses fractional synthetic offsets around them.
pub type ChatSeq = f64;

/// Surface placement marker carried by every message-producing Session event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceOp {
    Append,
    Replace { start_seq: u64, end_seq: u64 },
}

impl Serialize for SurfaceOp {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match *self {
            Self::Append => serializer.serialize_str("append"),
            Self::Replace { start_seq, end_seq } => serde_json::json!({
                "op": "replace",
                "startSeq": start_seq,
                "endSeq": end_seq,
            })
            .serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for SurfaceOp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        if value.as_str() == Some("append") {
            return Ok(Self::Append);
        }
        if value.get("op").and_then(Value::as_str) == Some("replace") {
            let start_seq = value.get("startSeq").and_then(Value::as_u64);
            let end_seq = value.get("endSeq").and_then(Value::as_u64);
            if let (Some(start_seq), Some(end_seq)) = (start_seq, end_seq) {
                return Ok(Self::Replace { start_seq, end_seq });
            }
        }
        Err(serde::de::Error::custom("invalid session surface op"))
    }
}

/// Durable or transient event shape consumed by business definitions.
///
/// Event payloads stay JSON because the Session event union is merge-extensible
/// and this crate must not freeze producer-owned fields into a client enum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventLike {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: u64,
    pub time: u64,
    #[serde(default)]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<SurfaceOp>,
}

/// Borrowed or owned event facts needed by turn-local chat folds. This lets
/// shell adapters project footers directly over the authoritative event window
/// without eagerly copying large assistant streams or tool payloads.
pub trait SessionEventFacts {
    fn event_type(&self) -> &str;
    fn seq(&self) -> u64;
    fn time(&self) -> u64;
    fn data(&self) -> &Value;
    fn surface_op(&self) -> Option<SurfaceOp>;

    fn data_u64(&self, key: &str) -> Option<u64> {
        self.data().get(key).and_then(Value::as_u64)
    }
}

impl SessionEventFacts for SessionEventLike {
    fn event_type(&self) -> &str {
        &self.event_type
    }
    fn seq(&self) -> u64 {
        self.seq
    }
    fn time(&self) -> u64 {
        self.time
    }
    fn data(&self) -> &Value {
        &self.data
    }
    fn surface_op(&self) -> Option<SurfaceOp> {
        self.surface_op
    }
}

/// Borrowed view over one durable event payload.
#[derive(Clone, Copy, Debug)]
pub struct SessionEventLikeRef<'a> {
    pub event_type: &'a str,
    pub seq: u64,
    pub time: u64,
    pub data: &'a Value,
    pub surface_op: Option<SurfaceOp>,
}

impl SessionEventFacts for SessionEventLikeRef<'_> {
    fn event_type(&self) -> &str {
        self.event_type
    }
    fn seq(&self) -> u64 {
        self.seq
    }
    fn time(&self) -> u64 {
        self.time
    }
    fn data(&self) -> &Value {
        self.data
    }
    fn surface_op(&self) -> Option<SurfaceOp> {
        self.surface_op
    }
}

impl SessionEventLike {
    pub fn new(event_type: impl Into<String>, seq: u64, time: u64, data: Value) -> Self {
        Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
            surface_op: None,
        }
    }

    pub fn surface(
        event_type: impl Into<String>,
        seq: u64,
        time: u64,
        data: Value,
        op: SurfaceOp,
    ) -> Self {
        Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
            surface_op: Some(op),
        }
    }

    pub fn is_type(&self, event_type: &str) -> bool {
        self.event_type == event_type
    }

    pub fn data_u64(&self, key: &str) -> Option<u64> {
        self.data.get(key).and_then(Value::as_u64)
    }

    pub fn data_str(&self, key: &str) -> Option<&str> {
        self.data.get(key).and_then(Value::as_str)
    }
}

/// Whether an event is a surface event, mirroring `isSurfaceEvent`.
pub fn is_surface_event(event: &SessionEventLike) -> bool {
    matches!(
        event.event_type.as_str(),
        "system/message"
            | "developer/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    ) && event.surface_op.is_some()
}

/// Whether an event entered the surface at its own log position.
pub fn is_append_surface_event(event: &SessionEventLike) -> bool {
    is_surface_event(event) && event.surface_op == Some(SurfaceOp::Append)
}

/// Whether an event replaced an existing model-visible range.
pub fn is_replacement_surface_event(event: &SessionEventLike) -> bool {
    is_surface_event(event) && matches!(event.surface_op, Some(SurfaceOp::Replace { .. }))
}

/// Lifecycle resolution shared by Turn and Step locations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocationStatus {
    Open,
    Closed,
    Unknown,
}

/// Definition-owned values are JSON at the engine boundary: independent owners
/// cannot share a closed Rust type without coupling plugin crates.
pub type LocationData = BTreeMap<String, Value>;

/// Immutable resolved boundary for one Agent step.
#[derive(Clone, Debug, PartialEq)]
pub struct StepLocation {
    pub turn: u32,
    pub step: u32,
    pub start: Option<SessionEventLike>,
    pub end: Option<SessionEventLike>,
    pub status: LocationStatus,
    pub data: LocationData,
}

/// Immutable resolved boundary for one Agent turn.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnLocation {
    pub turn: u32,
    pub start: Option<SessionEventLike>,
    pub end: Option<SessionEventLike>,
    pub status: LocationStatus,
    pub steps: Vec<StepLocation>,
    pub data: LocationData,
}

impl TurnLocation {
    pub fn bare(turn: u32, status: LocationStatus) -> Self {
        Self {
            turn,
            start: None,
            end: None,
            status,
            steps: Vec::new(),
            data: BTreeMap::new(),
        }
    }

    pub fn last_step(&self) -> u32 {
        self.steps.last().map_or(0, |step| step.step)
    }
}

/// Engine-owned placement of one matched event in the Session hierarchy.
#[derive(Clone, Debug, PartialEq)]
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
    pub fn coordinates(&self) -> (Option<u32>, Option<u32>) {
        match self {
            Self::Turn { turn } => (Some(turn.turn), None),
            Self::Step { turn, step } => (Some(turn.turn), Some(step.step)),
            Self::Session | Self::Unresolved => (None, None),
        }
    }

    pub fn turn(&self) -> Option<&TurnLocation> {
        match self {
            Self::Turn { turn } | Self::Step { turn, .. } => Some(turn),
            Self::Session | Self::Unresolved => None,
        }
    }

    pub fn closed_boundary(&self) -> bool {
        match self {
            Self::Step { turn, step } => {
                step.status == LocationStatus::Closed || turn.status == LocationStatus::Closed
            }
            Self::Turn { turn } => turn.status == LocationStatus::Closed,
            Self::Session | Self::Unresolved => false,
        }
    }
}

/// Lifecycle role assigned by a Definition match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationRole {
    Start,
    Update,
}

/// Definition-local identity and claim returned by matching one event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMatchResult {
    pub id: String,
    pub role: ConversationRole,
    pub exclusive: bool,
}

impl ConversationMatchResult {
    pub fn start(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role: ConversationRole::Start,
            exclusive: false,
        }
    }

    pub fn update(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            role: ConversationRole::Update,
            exclusive: false,
        }
    }
}

/// One event accepted by a Definition, with lifecycle role and resolved location.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationMatch {
    pub event: SessionEventLike,
    pub role: ConversationRole,
    pub location: ConversationLocation,
}

impl ConversationMatch {
    pub fn start(event: SessionEventLike, location: ConversationLocation) -> Self {
        Self {
            event,
            role: ConversationRole::Start,
            location,
        }
    }

    pub fn update(event: SessionEventLike, location: ConversationLocation) -> Self {
        Self {
            event,
            role: ConversationRole::Update,
            location,
        }
    }
}

/// Immutable public view of an assembled business Context.
#[derive(Clone, Debug)]
pub struct ConversationNodeContext<State> {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub matches: Vec<ConversationMatch>,
    pub start: Option<ConversationMatch>,
    pub state: Option<State>,
    /// Latest nodes by target. Values are JSON because renderers are merge-extensible.
    pub current: BTreeMap<String, Value>,
}

impl<State> ConversationNodeContext<State> {
    pub fn without_state(
        kind: &str,
        id: &str,
        matches: Vec<ConversationMatch>,
        start: Option<ConversationMatch>,
    ) -> Self {
        Self {
            key: conversation_context_key(kind, id),
            kind: kind.to_owned(),
            id: id.to_owned(),
            matches,
            start,
            state: None,
            current: BTreeMap::new(),
        }
    }

    pub fn with_state(mut self, state: State) -> Self {
        self.state = Some(state);
        self
    }

    pub fn location(&self) -> ConversationLocation {
        self.start
            .as_ref()
            .or_else(|| self.matches.first())
            .map_or(ConversationLocation::Unresolved, |m| m.location.clone())
    }
}

/// Read-only predecessor available while a start is evaluated.
#[derive(Clone, Debug)]
pub struct ConversationPreviousContext<State> {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub start_seq: u64,
    pub state: State,
    pub matches: Vec<ConversationMatch>,
}

/// Strictly-backward Context lookup supplied by the owning engine.
pub trait ConversationContextReader {
    fn previous_inbox(&self, kind: &str) -> Option<InboxPrevious>;
    fn previous_system_prompt(
        &self,
    ) -> Option<crate::units::u116c::request_prompt::SystemPromptState>;
    fn previous_request_prompt(
        &self,
    ) -> Option<crate::units::u116c::request_prompt::RequestPromptState>;
}

/// Type-erased predecessor payload used by state-only inbox definitions.
#[derive(Clone, Debug)]
pub struct InboxPrevious {
    pub state: crate::units::u116c::inbox::InboxState,
}

/// One location-data contribution published by a Definition.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationLocationData {
    pub kind: &'static str,
    pub turn: u32,
    pub key: &'static str,
    pub value: Value,
}

/// Requested materialization cadence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationPublication {
    None,
    AnimationFrame,
    Immediate,
}

/// Location hierarchy phase for business data publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationLocationDataScope {
    Step,
    Turn,
}

/// Build the stable collision-free Context key used by the web engine.
pub fn conversation_context_key(kind: &str, id: &str) -> String {
    format!("{}:{}{}", kind.encode_utf16().count(), kind, id)
}
