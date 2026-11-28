//! Session wire vocabulary and object seam used by the cache.
//!
//! The shared Rust session crate is not yet consumable from this lane without
//! changing the locked workspace dependency graph. These types mirror only the
//! fields and validation the projection cache relies on; integration should
//! adapt the canonical session implementation to [`SessionView`] rather than
//! duplicate session logic.

use std::any::Any;
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Maximum exact integer supported by the JavaScript Session log format.
pub const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
pub const SESSION_FORMAT_VERSION: u32 = 4;

fn js_nonnegative_integer(value: &Value) -> Option<u64> {
    if let Some(integer) = value.as_u64() {
        return Some(integer);
    }
    let number = value.as_f64()?;
    if number.is_finite() && number >= 0.0 && number.fract() == 0.0 && number <= u64::MAX as f64 {
        Some(number as u64)
    } else {
        None
    }
}

fn js_cursor_integer(value: &Value) -> Option<i64> {
    if value.as_i64() == Some(-1) {
        return Some(-1);
    }
    if let Some(number) = value.as_f64() {
        if number == -1.0 {
            return Some(-1);
        }
    }
    js_nonnegative_integer(value).and_then(|integer| i64::try_from(integer).ok())
}

/// A non-negative safe integer identifying an event position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionSeq(u64);

impl SessionSeq {
    pub fn get(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for SessionSeq {
    type Error = &'static str;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        if value > MAX_SAFE_INTEGER {
            return Err("SessionSeq must be a non-negative safe integer");
        }
        Ok(Self(value))
    }
}

impl From<SessionSeq> for u64 {
    fn from(value: SessionSeq) -> Self {
        value.get()
    }
}

impl Serialize for SessionSeq {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for SessionSeq {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        js_nonnegative_integer(&value)
            .and_then(|integer| Self::try_from(integer).ok())
            .ok_or_else(|| {
                dsh_prelude::serde::de::Error::custom(
                    "SessionSeq must be a non-negative safe integer",
                )
            })
    }
}

/// A non-negative safe integer identifying a log prefix length / event count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionLogOffset(u64);

impl SessionLogOffset {
    pub const ZERO: Self = Self(0);

    pub fn get(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for SessionLogOffset {
    type Error = &'static str;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        if value > MAX_SAFE_INTEGER {
            return Err("SessionLogOffset must be a non-negative safe integer");
        }
        Ok(Self(value))
    }
}

impl From<SessionLogOffset> for u64 {
    fn from(value: SessionLogOffset) -> Self {
        value.get()
    }
}

impl Serialize for SessionLogOffset {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        serializer.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for SessionLogOffset {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        js_nonnegative_integer(&value)
            .and_then(|integer| Self::try_from(integer).ok())
            .ok_or_else(|| {
                dsh_prelude::serde::de::Error::custom(
                    "SessionLogOffset must be a non-negative safe integer",
                )
            })
    }
}

/// Cursor over a Session log: `-1` when empty, or a valid `SessionSeq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionSeqCursor(i64);

impl SessionSeqCursor {
    pub const EMPTY: Self = Self(-1);

    pub fn get(self) -> i64 {
        self.0
    }

    pub fn from_seq(seq: SessionSeq) -> Self {
        Self(seq.get() as i64)
    }

    pub fn as_seq(self) -> Option<SessionSeq> {
        if self.0 < 0 {
            None
        } else {
            SessionSeq::try_from(self.0 as u64).ok()
        }
    }
}

impl Default for SessionSeqCursor {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl TryFrom<i64> for SessionSeqCursor {
    type Error = &'static str;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        if value < -1 || (value >= 0 && (value as u64) > MAX_SAFE_INTEGER) {
            return Err("SessionSeqCursor must be -1 or a non-negative safe integer");
        }
        Ok(Self(value))
    }
}

impl From<SessionSeqCursor> for i64 {
    fn from(value: SessionSeqCursor) -> Self {
        value.get()
    }
}

impl Serialize for SessionSeqCursor {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        serializer.serialize_i64(self.0)
    }
}

impl<'de> Deserialize<'de> for SessionSeqCursor {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        js_cursor_integer(&value)
            .and_then(|integer| Self::try_from(integer).ok())
            .ok_or_else(|| {
                dsh_prelude::serde::de::Error::custom(
                    "SessionSeqCursor must be -1 or a non-negative safe integer",
                )
            })
    }
}

/// Opaque branded Session identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Immutable Session header fields the cache can bind or pass to projection init.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: u64,
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// One immutable event envelope in a Session log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct EventEnvelope {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: SessionSeq,
    pub time: i64,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Value>,
}

/// Object seam for the exact live Session operations the cache needs.
///
/// The canonical session implementation can implement this local trait in an
/// integration adapter without the cache owning append, repair, or surface logic.
pub trait SessionView: Send + Sync {
    fn id(&self) -> SessionId;
    fn header(&self) -> SessionHeader;
    fn inherited_event_count(&self) -> SessionLogOffset;
    fn as_any(&self) -> &dyn Any;
}

/// Shared reference to one exact live Session object.
pub type SessionRef = Arc<dyn SessionView>;

/// In-memory Session implementation useful for tests and small adapters.
#[derive(Clone)]
pub struct MemorySession {
    inner: Arc<RwLock<MemorySessionInner>>,
}

#[derive(Debug)]
struct MemorySessionInner {
    header: SessionHeader,
    events: Vec<EventEnvelope>,
}

impl MemorySession {
    pub fn new(header: SessionHeader, events: Vec<EventEnvelope>) -> Result<Self, String> {
        for (index, event) in events.iter().enumerate() {
            if event.seq.get() != index as u64 {
                return Err(format!(
                    "session event seq {} does not match log position {index}",
                    event.seq.get(),
                ));
            }
        }
        Ok(Self {
            inner: Arc::new(RwLock::new(MemorySessionInner { header, events })),
        })
    }

    pub fn len(&self) -> usize {
        self.inner
            .read()
            .expect("memory session lock poisoned")
            .events
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn events(&self) -> Vec<EventEnvelope> {
        self.inner
            .read()
            .expect("memory session lock poisoned")
            .events
            .clone()
    }
}

impl SessionView for MemorySession {
    fn id(&self) -> SessionId {
        self.header().id
    }

    fn header(&self) -> SessionHeader {
        self.inner
            .read()
            .expect("memory session lock poisoned")
            .header
            .clone()
    }

    fn inherited_event_count(&self) -> SessionLogOffset {
        let guard = self.inner.read().expect("memory session lock poisoned");
        guard
            .events
            .iter()
            .rposition(|event| {
                event.kind == "session/end-seed"
                    && event
                        .data
                        .as_object()
                        .and_then(|data| data.get("inherited"))
                        .and_then(Value::as_bool)
                        == Some(true)
            })
            .and_then(|index| SessionLogOffset::try_from(index as u64).ok())
            .unwrap_or_default()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
