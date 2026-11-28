use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::feed::SessionReadFollower;
use super::types::{SessionId, SessionReadAction, SessionReadRecord, SessionReadState};

/// Coded failures of the host reading-state service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStatusError {
    NotFound { session_id: SessionId },
    Unavailable(String),
}

impl std::fmt::Display for SessionStatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { .. } => write!(f, "Session no longer exists"),
            Self::Unavailable(_) => write!(
                f,
                "Reading state could not be updated. Try the operation again; reload the page if synchronization is unavailable."
            ),
        }
    }
}

impl std::error::Error for SessionStatusError {}

struct Inner {
    records: Mutex<HashMap<SessionId, SessionReadRecord>>,
    followers: Mutex<Vec<SessionReadFollower>>,
    closing: Mutex<bool>,
}

/// One live follow generation: a complete filtered baseline plus the ordered
/// queue receiving subsequent whole-record replacements.
pub struct SessionReadFollow {
    pub baseline: Vec<SessionReadState>,
    pub follower: SessionReadFollower,
}

/// Shared host owner of in-memory reading records. History recorded before the
/// service starts is read: only a turn ending while this service runs raises a
/// natural completion reminder.
#[derive(Clone)]
pub struct SessionStatusService {
    inner: Arc<Inner>,
}

impl Default for SessionStatusService {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionStatusService {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                records: Mutex::new(HashMap::new()),
                followers: Mutex::new(Vec::new()),
                closing: Mutex::new(false),
            }),
        }
    }

    fn assert_open(&self) -> Result<(), SessionStatusError> {
        if *self
            .inner
            .closing
            .lock()
            .expect("session-status closing lock poisoned")
        {
            Err(SessionStatusError::Unavailable(
                "Session status service is closing".to_owned(),
            ))
        } else {
            Ok(())
        }
    }

    /// Observe a `turn/end` session event. Replayed restored history is not
    /// passed here by the adapter, exactly as in the Cordis event listener.
    pub fn complete_turn(&self, session_id: impl Into<SessionId>, turn: u64, failed: bool) {
        let session_id = session_id.into();
        let next = {
            let mut records = self
                .inner
                .records
                .lock()
                .expect("session records lock poisoned");
            let record = records.entry(session_id.clone()).or_default();
            record.completed_turn = turn;
            record.failed = failed;
            *record
        };
        self.publish(session_id, next);
    }

    /// Apply an explicit reminder change or automatic read acknowledgement.
    /// `exists` is the controller/persistence existence check supplied by the
    /// adapter so this package does not know either lane's concrete type.
    pub fn mark(
        &self,
        session_id: impl Into<SessionId>,
        action: SessionReadAction,
        exists: impl FnOnce(&SessionId) -> bool,
    ) -> Result<SessionReadState, SessionStatusError> {
        self.assert_open()?;
        let session_id = session_id.into();
        if !exists(&session_id) {
            return Err(SessionStatusError::NotFound {
                session_id: session_id.clone(),
            });
        }
        let next = {
            let mut records = self
                .inner
                .records
                .lock()
                .expect("session records lock poisoned");
            let record = records.entry(session_id.clone()).or_default();
            let next = SessionReadRecord {
                completed_turn: record.completed_turn,
                failed: record.failed,
                read_turn: if matches!(action, SessionReadAction::Unread) {
                    record.read_turn
                } else {
                    let through_turn = match action {
                        SessionReadAction::Unread => 0,
                        SessionReadAction::Read { through_turn }
                        | SessionReadAction::Acknowledge { through_turn } => through_turn,
                    };
                    record
                        .read_turn
                        .max(through_turn.min(record.completed_turn))
                },
                manual_unread: match action {
                    SessionReadAction::Unread => true,
                    SessionReadAction::Read { .. } => false,
                    SessionReadAction::Acknowledge { .. } => record.manual_unread,
                },
            };
            *record = next;
            next
        };
        self.publish(session_id.clone(), next);
        Ok(next.view(session_id))
    }

    /// Start one follow generation. The baseline is filtered by the supplied
    /// access predicate before any follower is exposed.
    pub fn follow(
        &self,
        allows: impl Fn(&SessionId) -> bool,
    ) -> Result<SessionReadFollow, SessionStatusError> {
        self.assert_open()?;
        let follower = SessionReadFollower::new();
        let baseline = self
            .inner
            .records
            .lock()
            .expect("session records lock poisoned")
            .iter()
            .filter(|(id, _)| allows(id))
            .map(|(id, record)| record.view(id.clone()))
            .collect();
        self.inner
            .followers
            .lock()
            .expect("session followers lock poisoned")
            .push(follower.clone());
        Ok(SessionReadFollow { baseline, follower })
    }

    /// Close every follower and discard in-memory records during service teardown.
    pub fn close(&self) {
        *self
            .inner
            .closing
            .lock()
            .expect("session-status closing lock poisoned") = true;
        let followers = std::mem::take(
            &mut *self
                .inner
                .followers
                .lock()
                .expect("session followers lock poisoned"),
        );
        for follower in followers {
            follower.close();
        }
        self.inner
            .records
            .lock()
            .expect("session records lock poisoned")
            .clear();
    }

    fn publish(&self, session_id: SessionId, record: SessionReadRecord) {
        let state = record.view(session_id);
        let mut followers = self
            .inner
            .followers
            .lock()
            .expect("session followers lock poisoned");
        followers.retain(|follower| !follower.is_closed());
        for follower in followers.iter() {
            follower.push_changed(state.clone());
        }
    }
}
