//! A bounded output queue for one Remote stream generation.
//!
//! Slow followers fail explicitly; a later attachment recovers from the screen. The queue accounts exactly the
//! compact JSON UTF-8 frame bytes visible on the wire, matching the TypeScript `Buffer.byteLength(JSON.stringify(...))`
//! contract.

use super::signal::CancelToken;
use super::types::TerminalFrame;
use dsh_prelude::tokio::sync::Notify;
use std::collections::VecDeque;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct FollowerState {
    queue: VecDeque<(TerminalFrame, usize)>,
    bytes: usize,
    closed: bool,
    finished: bool,
    failure: Option<TerminalFollowerError>,
}

impl Default for FollowerState {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            bytes: 0,
            closed: false,
            finished: false,
            failure: None,
        }
    }
}

/// Explicit failure of one output follower; the terminal itself remains alive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalFollowerError(pub String);

impl Display for TerminalFollowerError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for TerminalFollowerError {}

/// Bounded ordered frame queue for one output attachment.
#[derive(Clone, Debug)]
pub struct TerminalFollower {
    max_bytes: usize,
    state: Arc<Mutex<FollowerState>>,
    wake: Arc<Notify>,
}

impl TerminalFollower {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            state: Arc::new(Mutex::new(FollowerState::default())),
            wake: Arc::new(Notify::new()),
        }
    }

    /// Whether this attachment still accepts input and output.
    pub fn active(&self) -> bool {
        let state = self.state.lock().expect("terminal follower state poisoned");
        !state.closed && !state.finished
    }

    /// Queue a frame or fail this follower when its byte limit is exceeded.
    pub fn push(&self, frame: TerminalFrame) {
        let bytes = encoded_frame_bytes(&frame);
        let mut state = self.state.lock().expect("terminal follower state poisoned");
        if state.closed || state.finished {
            return;
        }
        if state.bytes + bytes > self.max_bytes {
            drop(state);
            self.fail(TerminalFollowerError(
                "Terminal output consumer exceeded its buffer; reconnect to recover the current screen".into(),
            ));
            return;
        }
        state.queue.push_back((frame, bytes));
        state.bytes += bytes;
        drop(state);
        self.wake.notify_one();
    }

    /// Fail this attachment without stopping its terminal; failures after finish or close are ignored.
    pub fn fail(&self, error: TerminalFollowerError) {
        if !self.active() {
            return;
        }
        {
            let mut state = self.state.lock().expect("terminal follower state poisoned");
            state.failure = Some(error);
        }
        self.close();
    }

    /// Finish after delivering every queued frame, including the final exit state.
    pub fn finish(&self) {
        self.state
            .lock()
            .expect("terminal follower state poisoned")
            .finished = true;
        self.wake.notify_one();
    }

    /// Stop this follower without stopping its terminal.
    pub fn close(&self) {
        {
            let mut state = self.state.lock().expect("terminal follower state poisoned");
            state.closed = true;
            state.queue.clear();
            state.bytes = 0;
        }
        self.wake.notify_one();
    }

    /// Receive the next frame, following the generator contract of the TypeScript oracle:
    /// queued output drains after graceful finish, cancellation discards it immediately, and overflow is an error.
    pub async fn next(
        &self,
        cancellation: &CancelToken,
    ) -> Result<Option<TerminalFrame>, TerminalFollowerError> {
        if cancellation.is_aborted() {
            self.close();
        }
        loop {
            {
                let mut state = self.state.lock().expect("terminal follower state poisoned");
                if state.closed {
                    if let Some(error) = state.failure.clone() {
                        return Err(error);
                    }
                    return Ok(None);
                }
                if let Some((frame, bytes)) = state.queue.pop_front() {
                    state.bytes = state.bytes.saturating_sub(bytes);
                    return Ok(Some(frame));
                }
                if state.finished {
                    return Ok(None);
                }
            }
            let notified = self.wake.notified();
            dsh_prelude::tokio::select! {
                _ = notified => {}
                _ = cancellation.cancelled() => self.close(),
            }
        }
    }
}

/// Exact compact JSON encoded byte size for one frame.
pub fn encoded_frame_bytes(frame: &TerminalFrame) -> usize {
    dsh_prelude::serde_json::to_vec(frame).map_or(usize::MAX, |bytes| bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("stream test runtime")
            .block_on(future)
    }

    fn frame() -> TerminalFrame {
        TerminalFrame::Output {
            sequence: 1,
            data: "终端".into(),
        }
    }

    #[test]
    fn exact_limit_and_graceful_finish() {
        block_on(async {
            let frame = frame();
            let follower = TerminalFollower::new(encoded_frame_bytes(&frame));
            let cancel = CancelToken::new();
            follower.push(frame.clone());
            assert_eq!(follower.next(&cancel).await.unwrap(), Some(frame.clone()));
            follower.push(frame.clone());
            follower.finish();
            follower.push(TerminalFrame::Output {
                sequence: 2,
                data: "ignored".into(),
            });
            assert_eq!(follower.next(&cancel).await.unwrap(), Some(frame));
            assert_eq!(follower.next(&cancel).await.unwrap(), None);
        });
    }

    #[test]
    fn overflow_fails_with_recovery_guidance() {
        block_on(async {
            let frame = frame();
            let follower = TerminalFollower::new(encoded_frame_bytes(&frame));
            follower.push(frame.clone());
            follower.push(frame);
            assert!(
                follower
                    .next(&CancelToken::new())
                    .await
                    .unwrap_err()
                    .0
                    .contains("reconnect to recover")
            );
        });
    }

    #[test]
    fn close_discards_queued_data() {
        block_on(async {
            let follower = TerminalFollower::new(1000);
            follower.push(frame());
            follower.close();
            follower.push(frame());
            assert_eq!(follower.next(&CancelToken::new()).await.unwrap(), None);
        });
    }
}
