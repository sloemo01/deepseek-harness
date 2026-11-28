use std::collections::HashMap;
use std::sync::Arc;

use dsh_prelude::async_trait;

use super::observable::SnapshotStore;
use super::types::{SessionId, SessionReadAction, SessionReadState};

/// Reading records retained during reconnection; mutations require a ready baseline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionReadSnapshot {
    pub items: HashMap<SessionId, SessionReadState>,
    pub ready: bool,
}

/// Narrow generated-remote facade used by the reading model. The transport
/// adapter owns serialization and error mapping; this model owns projection
/// semantics and never optimistically rewrites Host records.
#[async_trait]
pub trait SessionStatusRemote: Send + Sync {
    async fn mark(&self, session_id: &SessionId, action: SessionReadAction) -> Result<(), String>;
}

/// Client projection of the ordered Host stream.
pub struct SessionReadModel<R> {
    /// Current records and baseline readiness, synchronously published at every commit.
    pub state: SnapshotStore<SessionReadSnapshot>,
    remote: Arc<R>,
}

impl<R> Clone for SessionReadModel<R> {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            remote: Arc::clone(&self.remote),
        }
    }
}

impl<R: SessionStatusRemote> SessionReadModel<R> {
    pub fn new(remote: Arc<R>) -> Self {
        Self {
            state: SnapshotStore::new(SessionReadSnapshot::default()),
            remote,
        }
    }

    /// Replace the complete projection for a new connection generation.
    pub fn replace(&self, items: Vec<SessionReadState>) {
        let items = items
            .into_iter()
            .map(|item| (item.session_id.clone(), item))
            .collect();
        self.state.set(SessionReadSnapshot { items, ready: true });
    }

    /// Accept the next committed whole-record update from the ordered subscription.
    pub fn accept(&self, item: SessionReadState) {
        self.state.update(|snapshot| {
            snapshot.items.insert(item.session_id.clone(), item);
        });
    }

    /// Retain the last projection while disabling writes until a new baseline.
    pub fn disconnected(&self) {
        self.state.update(|snapshot| snapshot.ready = false);
    }

    /// Mark the session through the latest completion known to this client.
    pub async fn mark(&self, session_id: &str, unread: bool) -> Result<(), String> {
        let through_turn = self.state.with_snapshot(|snapshot| {
            snapshot
                .items
                .get(session_id)
                .map_or(0, |record| record.completed_turn)
        });
        let action = if unread {
            SessionReadAction::Unread
        } else {
            SessionReadAction::Read { through_turn }
        };
        self.send(session_id, action).await
    }

    /// Acknowledge content received by the visible session view. `clear_manual`
    /// selects the explicit `read` operation; otherwise the automatic
    /// acknowledgement must leave a manual unread reminder intact.
    pub async fn acknowledge(
        &self,
        session_id: &str,
        through_turn: u64,
        clear_manual: bool,
    ) -> Result<(), String> {
        let action = if clear_manual {
            SessionReadAction::Read { through_turn }
        } else {
            SessionReadAction::Acknowledge { through_turn }
        };
        self.send(session_id, action).await
    }

    async fn send(&self, session_id: &str, action: SessionReadAction) -> Result<(), String> {
        if !self.state.with_snapshot(|snapshot| snapshot.ready) {
            return Err("Reading state is unavailable. Reload the page to reconnect.".to_owned());
        }
        self.remote.mark(&session_id.to_owned(), action).await
    }
}
