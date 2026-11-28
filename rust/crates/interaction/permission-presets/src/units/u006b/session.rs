//! Cross-lane facades for the live Session log.
//!
//! The owning migration lanes (`dsh-session` for the Session log,
//! `dsh-agent`/`dsh-core` for the live-session registry) are still migration
//! placeholders, so this unit defines the narrowest possible seams it consumes:
//!
//! - [`PermissionSession`]: append-only event log with an ordered read view.
//!   The oracle's `Session.append` is synchronous and infallible for a live
//!   session; the trait mirrors that.
//! - [`LiveSessions`]: the `ctx.sessions.get(id)` lookup the `set` Remote uses
//!   to resolve its target before writing.
//!
//! [`MemorySession`] is a faithful in-memory implementation used by this
//! unit's tests and usable by integration harnesses until the real session
//! crate lands; its event order and payload shapes are the oracle's.

use std::sync::Mutex;

use dsh_core::ids::SessionId;
use serde_json::Value;

use crate::units::u006b::projection::{PermissionProjectionState, fold_events};

/// One committed session event as the permission domain reads it: the
/// discriminant plus its payload. Sequence numbers and timestamps belong to
/// the log owner and are irrelevant to the fold.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEventView {
    pub kind: String,
    pub data: Value,
}

/// The narrow live-Session seam the permission service writes through.
///
/// Cross-lane facade: the integration pass is expected to implement this
/// trait for the real `dsh-session` Session handle (one-line delegation per
/// method) and delete nothing else here.
pub trait PermissionSession: Send + Sync {
    /// The session's stable id.
    fn id(&self) -> SessionId;
    /// Append exactly one event of `kind` with `data` — the switch IS its
    /// event; nothing mutates knob state out of band.
    fn append(&self, kind: &str, data: Value);
    /// Ordered read view of every committed event.
    fn events(&self) -> Vec<SessionEventView>;

    /// The folded permission state of this session's current log.
    fn permission_state(&self) -> PermissionProjectionState {
        let events = self.events();
        fold_events(
            events
                .iter()
                .map(|event| (event.kind.as_str(), &event.data)),
        )
    }
}

/// The `ctx.sessions` lookup seam: only live sessions held by this process are
/// writable; persisted-only sessions are refused because they have no live log
/// to append to.
pub trait LiveSessions: Send + Sync {
    /// Read the live Session carrying `id`, if this process holds one.
    fn get(&self, id: &SessionId) -> Option<std::sync::Arc<dyn PermissionSession>>;
}

/// In-memory live session with oracle-exact event ordering.
pub struct MemorySession {
    id: SessionId,
    events: Mutex<Vec<SessionEventView>>,
}

impl MemorySession {
    pub fn new(id: SessionId) -> Self {
        Self {
            id,
            events: Mutex::new(Vec::new()),
        }
    }

    /// Build a session whose log starts as a copy of `seed` — the constructor
    /// seed a resumed session replays.
    pub fn seeded(id: SessionId, seed: Vec<SessionEventView>) -> Self {
        Self {
            id,
            events: Mutex::new(seed),
        }
    }
}

impl PermissionSession for MemorySession {
    fn id(&self) -> SessionId {
        self.id.clone()
    }

    fn append(&self, kind: &str, data: Value) {
        self.events
            .lock()
            .expect("memory session poisoned")
            .push(SessionEventView {
                kind: kind.to_owned(),
                data,
            });
    }

    fn events(&self) -> Vec<SessionEventView> {
        self.events.lock().expect("memory session poisoned").clone()
    }
}
