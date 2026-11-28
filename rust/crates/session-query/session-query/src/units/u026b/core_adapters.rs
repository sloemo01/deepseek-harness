//! Adapters from the core in-memory Session runtime to this crate's live-store
//! corpus port.

use std::collections::BTreeMap;
use std::sync::Arc;

use dsh_core_session::{EventEnvelope, SessionHeader as CoreSessionHeader};
use dsh_core_session::units::u023a::{LiveSession, SessionStore};
use dsh_core_session::{SessionLogOffset as CoreLogOffset, SessionSeq as CoreSessionSeq};
use serde_json::Value;

use super::corpus::{LiveSessionSnapshot, LiveSessionStore};
use super::types::{SessionEvent, SessionHeader, SurfaceOp};

fn exact_i64(value: u64, field: &str) -> i64 {
    i64::try_from(value).unwrap_or_else(|_| panic!("validated session {field} exceeds i64"))
}

fn convert_seq(value: CoreSessionSeq) -> i64 {
    exact_i64(value.get(), "sequence")
}

fn convert_offset(value: CoreLogOffset) -> i64 {
    exact_i64(value.get(), "log offset")
}

/// Convert the authoritative core header into the query crate's wire-shaped
/// header. The core type is validated before it enters a live Session; numeric
/// casts are exact for that validated safe-integer domain.
pub fn query_session_header(header: &CoreSessionHeader) -> SessionHeader {
    SessionHeader {
        version: header.version,
        id: header.id.to_string(),
        created_at: exact_i64(header.created_at, "createdAt"),
        cwd: header.cwd.clone(),
        parent_session: header.parent_session.as_ref().map(ToString::to_string),
        is_seeded: header.is_seeded,
        origin: header.origin.map(|origin| match origin {
            dsh_core_session::SessionOrigin::Subagent => "subagent".to_owned(),
        }),
        delegation_depth: header.delegation_depth,
        agent_preset: header.agent_preset.clone(),
        extra: BTreeMap::new(),
    }
}

fn surface_op(value: &Value) -> SurfaceOp {
    serde_json::from_value(value.clone()).expect("validated live session surfaceOp")
}

fn source_event_seqs(value: Option<&Value>) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|seq| {
            let seq = seq.as_u64().expect("validated sourceEventSeqs integer");
            convert_seq(CoreSessionSeq::try_from(seq).expect("validated sourceEventSeqs seq"))
        })
        .collect()
}

/// Convert one immutable core event losslessly for querying. `ignorable` is
/// retained through the query event's flattened extension map because the
/// query-facing envelope does not promote that marker to a named field.
pub fn query_session_event(event: &EventEnvelope) -> SessionEvent {
    let mut extra = BTreeMap::new();
    if let Some(ignorable) = event.ignorable {
        extra.insert("ignorable".to_owned(), Value::Bool(ignorable));
    }
    SessionEvent {
        event_type: event.kind.clone(),
        seq: convert_seq(event.seq),
        time: event.time,
        data: event.data.clone(),
        surface_op: event.surface_op.as_ref().map(surface_op),
        source_event_seqs: source_event_seqs(event.source_event_seqs.as_ref()),
        extra,
    }
}

/// Detached live snapshot conversion shared by `get` and `list`.
pub fn live_session_snapshot(session: &LiveSession) -> LiveSessionSnapshot {
    LiveSessionSnapshot {
        header: query_session_header(&session.header()),
        inherited_event_count: convert_offset(session.inherited_event_count()),
        events: session.events().iter().map(query_session_event).collect(),
    }
}

/// Live corpus store backed by the core `ctx.sessions`-equivalent SessionStore.
/// `list` uses the store's atomic registry snapshot rather than racing separate
/// id enumeration and lookup operations.
#[derive(Clone)]
pub struct CoreLiveSessionStore {
    store: SessionStore,
}

impl CoreLiveSessionStore {
    pub fn new(store: SessionStore) -> Self {
        Self { store }
    }

    pub fn shared(store: Arc<SessionStore>) -> Self {
        Self {
            store: store.as_ref().clone(),
        }
    }

    pub fn store(&self) -> &SessionStore {
        &self.store
    }
}

impl LiveSessionStore for CoreLiveSessionStore {
    fn get(&self, session_id: &String) -> Option<LiveSessionSnapshot> {
        self.store
            .get(&dsh_core_session::SessionId::from(session_id.clone()))
            .map(|session| live_session_snapshot(&session))
    }

    fn list(&self) -> Vec<LiveSessionSnapshot> {
        self.store
            .list()
            .iter()
            .map(live_session_snapshot)
            .collect()
    }
}
