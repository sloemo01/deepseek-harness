//! Adapter from the client Session Controller's resident Session object to the
//! narrow paging facade consumed by the Statistics plugin.

use std::sync::{Arc, Mutex};

use dsh_api_session_controller::units::u003::{OpenState, Session};
use dsh_prelude::async_trait;

use super::plugin::{SessionOpenState, StatsSession, StatsSessionSnapshot};

/// Statistics paging facade backed by one exact resident Controller Session.
///
/// The adapter deliberately holds the same `Arc<Session>` used by the owning
/// binding: paging state and subscriptions therefore always observe the live
/// object rather than a copied snapshot.
#[derive(Clone)]
pub struct ControllerStatsSession {
    session: Arc<Session>,
}

impl ControllerStatsSession {
    pub fn new(session: Arc<Session>) -> Self {
        Self { session }
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }
}

#[async_trait]
impl StatsSession for ControllerStatsSession {
    fn snapshot(&self) -> StatsSessionSnapshot {
        let snapshot = self.session.snapshot();
        StatsSessionSnapshot {
            open_state: match snapshot.open_state {
                OpenState::Open => SessionOpenState::Open,
                OpenState::Error => SessionOpenState::Error,
                OpenState::Cold | OpenState::Loading => SessionOpenState::Opening,
            },
            loading_older: snapshot.loading_older,
            has_more: snapshot.has_more,
        }
    }

    fn subscribe(&self, listener: Box<dyn FnMut() + Send + Sync>) -> Box<dyn FnOnce() + Send> {
        let listener = Arc::new(Mutex::new(listener));
        let unsubscribe = self.session.subscribe(Arc::new(move || {
            if let Ok(mut listener) = listener.lock() {
                (listener)();
            }
        }));
        Box::new(move || unsubscribe())
    }

    async fn load_older(&self) {
        self.session.load_older(false).await;
    }
}
