use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use dsh_prelude::tokio::sync::Notify;

use super::types::{SessionReadFrame, SessionReadState};

#[derive(Default)]
struct Shared {
    frames: Mutex<VecDeque<SessionReadState>>,
    failure: Mutex<Option<String>>,
    closed: Mutex<bool>,
    wake: Notify,
}

/// Cancellation-owned ordered queue for one reading-state follow generation.
/// Closing discards queued frames: reconnecting consumers always restart from
/// a complete baseline, so stale updates must not cross a generation boundary.
#[derive(Clone, Default)]
pub struct SessionReadFollower {
    shared: Arc<Shared>,
}

impl SessionReadFollower {
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueue one committed whole-record replacement while the generation is active.
    pub fn push_changed(&self, state: SessionReadState) {
        if *self
            .shared
            .closed
            .lock()
            .expect("follower closed lock poisoned")
        {
            return;
        }
        self.shared
            .frames
            .lock()
            .expect("follower frame lock poisoned")
            .push_back(state);
        self.shared.wake.notify_one();
    }

    /// Wake the reader and end this generation, preserving the first close reason.
    pub fn close(&self) {
        self.close_with_failure(None::<String>);
    }

    pub fn close_with_error(&self, failure: impl Into<String>) {
        self.close_with_failure(Some(failure));
    }

    fn close_with_failure(&self, failure: Option<impl Into<String>>) {
        {
            let mut closed = self
                .shared
                .closed
                .lock()
                .expect("follower closed lock poisoned");
            if *closed {
                return;
            }
            *closed = true;
            if let Some(failure) = failure {
                let mut slot = self
                    .shared
                    .failure
                    .lock()
                    .expect("follower failure lock poisoned");
                if slot.is_none() {
                    *slot = Some(failure.into());
                }
            }
            self.shared
                .frames
                .lock()
                .expect("follower frame lock poisoned")
                .clear();
        }
        self.shared.wake.notify_waiters();
    }

    pub fn is_closed(&self) -> bool {
        *self
            .shared
            .closed
            .lock()
            .expect("follower closed lock poisoned")
    }

    /// Consume ordered updates until teardown or stream failure. A terminal
    /// failure is returned only after closure; queued frames are intentionally
    /// not replayed because the next generation starts with a baseline.
    pub async fn read(&self) -> Result<Option<SessionReadFrame>, String> {
        loop {
            let frame = self
                .shared
                .frames
                .lock()
                .expect("follower frame lock poisoned")
                .pop_front();
            if let Some(state) = frame {
                return Ok(Some(SessionReadFrame::Changed { state }));
            }
            if self.is_closed() {
                let failure = self
                    .shared
                    .failure
                    .lock()
                    .expect("follower failure lock poisoned")
                    .clone();
                return match failure {
                    Some(failure) => Err(failure),
                    None => Ok(None),
                };
            }
            self.shared.wake.notified().await;
        }
    }
}
