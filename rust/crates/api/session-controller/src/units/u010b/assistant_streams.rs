//! Assistant stream baselines and per-connection subscriptions.

use crate::units::u002::assistant_stream::{
    AssistantStreamAccumulator as CompactStreamAccumulator, TimedStreamChunk,
};
use crate::units::u003::remote::CancelToken;
use crate::units::u003::wire::{
    LlmAttemptId, RemoteFailure, SessionAssistantStreamAttempt, SessionAssistantStreamBaseline,
    SessionAssistantStreamFrame, SessionId,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Mutex as AsyncMutex, mpsc};

#[derive(Debug)]
struct MutableAttempt {
    attempt_id: LlmAttemptId,
    started_after_seq: i64,
    turn: u32,
    step: u32,
    stream: CompactStreamAccumulator,
    next_index: u64,
}

/// Folds dense Agent frames and materializes one shared immutable reconnect
/// baseline per accepted revision.
#[derive(Debug, Default)]
pub struct SessionAssistantStreamAccumulator {
    active_attempt: Option<MutableAttempt>,
    revision: u64,
    snapshot_value: Option<SessionAssistantStreamBaseline>,
}

impl SessionAssistantStreamAccumulator {
    /// Fold one trusted frame from the current attached Agent lifecycle.
    pub fn accept(&mut self, frame: &SessionAssistantStreamFrame, durable_cursor: i64) {
        let frame_revision = frame_revision(frame);
        if matches!(
            frame,
            SessionAssistantStreamFrame::Start { revision: 1, .. }
        ) && self.revision != 0
        {
            self.active_attempt = None;
            self.revision = 0;
        }
        if frame_revision != self.revision + 1 {
            self.active_attempt = None;
            self.revision = frame_revision;
            self.snapshot_value = None;
            return;
        }
        self.revision = frame_revision;
        match frame {
            SessionAssistantStreamFrame::Start {
                attempt_id,
                turn,
                step,
                ..
            } => {
                self.active_attempt = Some(MutableAttempt {
                    attempt_id: attempt_id.clone(),
                    started_after_seq: durable_cursor,
                    turn: *turn,
                    step: *step,
                    stream: CompactStreamAccumulator::default(),
                    next_index: 0,
                });
            }
            SessionAssistantStreamFrame::Chunk {
                attempt_id,
                index,
                time,
                chunk,
                ..
            } => {
                let valid = self.active_attempt.as_ref().is_some_and(|attempt| {
                    attempt.attempt_id == *attempt_id && attempt.next_index == *index
                });
                if !valid {
                    self.active_attempt = None;
                } else if let Some(attempt) = self.active_attempt.as_mut() {
                    // Frames reaching this fold are trusted Agent lifecycle frames. The
                    // compact accumulator validates their owner chunk shape.
                    let _ = attempt.stream.push(TimedStreamChunk {
                        time: *time,
                        chunk: chunk.clone(),
                    });
                    attempt.next_index += 1;
                }
            }
            SessionAssistantStreamFrame::End { .. } => {
                self.active_attempt = None;
            }
        }
        self.snapshot_value = None;
    }

    /// Read the cached reconnect baseline.
    pub fn snapshot(&mut self) -> SessionAssistantStreamBaseline {
        if let Some(snapshot) = &self.snapshot_value {
            return snapshot.clone();
        }
        let snapshot = SessionAssistantStreamBaseline {
            revision: self.revision,
            active_attempt: self.active_attempt.as_ref().map(|attempt| {
                SessionAssistantStreamAttempt {
                    attempt_id: attempt.attempt_id.clone(),
                    started_after_seq: attempt.started_after_seq,
                    turn: attempt.turn,
                    step: attempt.step,
                    next_index: attempt.next_index,
                    stream: attempt.stream.snapshot(),
                }
            }),
        };
        self.snapshot_value = Some(snapshot.clone());
        snapshot
    }
}

fn frame_revision(frame: &SessionAssistantStreamFrame) -> u64 {
    match frame {
        SessionAssistantStreamFrame::Start { revision, .. }
        | SessionAssistantStreamFrame::Chunk { revision, .. }
        | SessionAssistantStreamFrame::End { revision, .. } => *revision,
    }
}

/// An assistant notification emitted to one Web follower.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "assistant-stream")]
pub struct AssistantEntry {
    pub frame: SessionAssistantStreamFrame,
}

/// Raw notification plus its connection-local arrival position.
#[derive(Clone, Debug)]
pub struct AssistantItem {
    pub frame: SessionAssistantStreamFrame,
    pub ordinal: u64,
}

struct ListenerState {
    session_id: SessionId,
    ordinal: AtomicU64,
    cut: AtomicU64,
    disposed: AtomicBool,
    sender: mpsc::UnboundedSender<AssistantItem>,
}

struct HubInner {
    streams: HashMap<SessionId, SessionAssistantStreamAccumulator>,
    listeners: HashMap<u64, Arc<ListenerState>>,
    next_listener: u64,
}

/// One accumulator per live Session, shared by every subscription bound to it.
///
/// Host integration feeds `agent/assistant-stream` and `agent/disposed` into
/// this hub. The hub owns the same state the Cordis listeners own in TypeScript.
pub struct SessionAssistantStreamsListener {
    inner: Arc<Mutex<HubInner>>,
}

impl Default for SessionAssistantStreamsListener {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionAssistantStreamsListener {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HubInner {
                streams: HashMap::new(),
                listeners: HashMap::new(),
                next_listener: 0,
            })),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubInner> {
        self.inner
            .lock()
            .expect("assistant stream hub lock poisoned")
    }

    /// Fold one Agent frame into the Session accumulator and fan it out to bound listeners.
    ///
    /// `session_seq` is the live Session's current durable sequence. The wire
    /// `startedAfterSeq` is `seq - 1`, or `-1` when the Session is still empty.
    pub fn accept_agent_frame(
        &self,
        session_id: &SessionId,
        frame: &SessionAssistantStreamFrame,
        session_seq: i64,
    ) {
        let durable_cursor = if session_seq == 0 {
            -1
        } else {
            session_seq - 1
        };
        let listeners = {
            let mut inner = self.lock();
            inner
                .streams
                .entry(session_id.clone())
                .or_default()
                .accept(frame, durable_cursor);
            inner
                .listeners
                .values()
                .filter(|listener| listener.session_id == *session_id)
                .cloned()
                .collect::<Vec<_>>()
        };
        let wire = match frame {
            SessionAssistantStreamFrame::Start {
                attempt_id,
                revision,
                turn,
                step,
                ..
            } => SessionAssistantStreamFrame::Start {
                attempt_id: attempt_id.clone(),
                revision: *revision,
                started_after_seq: durable_cursor,
                turn: *turn,
                step: *step,
            },
            SessionAssistantStreamFrame::Chunk { .. } | SessionAssistantStreamFrame::End { .. } => {
                frame.clone()
            }
        };
        for listener in listeners {
            if listener.disposed.load(Ordering::SeqCst) {
                continue;
            }
            let ordinal = listener.ordinal.fetch_add(1, Ordering::SeqCst) + 1;
            let _ = listener.sender.send(AssistantItem {
                frame: wire.clone(),
                ordinal,
            });
        }
    }

    /// Drop reconnect state for a disposed Agent.
    pub fn dispose_agent(&self, session_id: &SessionId) {
        self.lock().streams.remove(session_id);
    }

    /// Bind one connection to a Session assistant stream.
    pub fn bind(
        self: &Arc<Self>,
        session_id: SessionId,
        signal: CancelToken,
    ) -> Result<AssistantStreamListener, RemoteFailure> {
        signal.throw_if_cancelled()?;
        let (sender, receiver) = mpsc::unbounded_channel();
        let state = Arc::new(ListenerState {
            session_id: session_id.clone(),
            ordinal: AtomicU64::new(0),
            cut: AtomicU64::new(0),
            disposed: AtomicBool::new(false),
            sender,
        });
        let id = {
            let mut inner = self.lock();
            inner.next_listener += 1;
            let id = inner.next_listener;
            inner.listeners.insert(id, state.clone());
            id
        };
        let listener = AssistantStreamListener {
            id,
            hub: Arc::downgrade(self),
            state,
            receiver: AsyncMutex::new(receiver),
        };
        // Cancellation removes the registration and wakes downstream consumers by
        // closing their sender, mirroring AbortSignal-owned subscription cleanup.
        let weak_hub = Arc::downgrade(self);
        let weak_state = Arc::downgrade(&listener.state);
        tokio::spawn(async move {
            signal.cancelled().await;
            if let Some(state) = weak_state.upgrade() {
                state.disposed.store(true, Ordering::SeqCst);
            }
            if let Some(hub) = weak_hub.upgrade() {
                hub.lock().listeners.remove(&id);
            }
        });
        Ok(listener)
    }

    /// Read the current reconnect baseline for one Session.
    pub fn snapshot_for(&self, session_id: &SessionId) -> SessionAssistantStreamBaseline {
        let mut inner = self.lock();
        inner
            .streams
            .get_mut(session_id)
            .map(SessionAssistantStreamAccumulator::snapshot)
            .unwrap_or(SessionAssistantStreamBaseline {
                revision: 0,
                active_attempt: None,
            })
    }

    fn unregister(&self, id: u64) {
        self.lock().listeners.remove(&id);
    }
}

impl Drop for SessionAssistantStreamsListener {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.streams.clear();
            inner.listeners.clear();
        }
    }
}

/// Writes assistant notifications into one connection-local stream.
pub struct AssistantStreamListener {
    id: u64,
    hub: Weak<SessionAssistantStreamsListener>,
    state: Arc<ListenerState>,
    receiver: AsyncMutex<mpsc::UnboundedReceiver<AssistantItem>>,
}

impl AssistantStreamListener {
    /// Read the baseline and local arrival cut captured synchronously together.
    pub fn snapshot(&self) -> (SessionAssistantStreamBaseline, u64) {
        let baseline = self
            .hub
            .upgrade()
            .map(|hub| hub.snapshot_for(&self.state.session_id))
            .unwrap_or(SessionAssistantStreamBaseline {
                revision: 0,
                active_attempt: None,
            });
        (baseline, self.state.ordinal.load(Ordering::SeqCst))
    }

    /// Set the local snapshot cut before queue consumption.
    pub fn set_ordinal_cut(&self, ordinal: u64) {
        self.state.cut.store(ordinal, Ordering::SeqCst);
    }

    /// Consume the next transformed assistant entry. Items at or before the
    /// snapshot cut and every item after disposal are filtered at consumption
    /// time, exactly like the ListenerBuffer transform in the oracle.
    pub async fn next(&self) -> Option<AssistantEntry> {
        loop {
            let item = {
                let mut receiver = self.receiver.lock().await;
                receiver.recv().await
            }?;
            if self.state.disposed.load(Ordering::SeqCst)
                || item.ordinal <= self.state.cut.load(Ordering::SeqCst)
            {
                continue;
            }
            return Some(AssistantEntry { frame: item.frame });
        }
    }

    /// Dispose this listener and its registration.
    pub fn dispose(&self) {
        if self.state.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(hub) = self.hub.upgrade() {
            hub.unregister(self.id);
        }
    }
}

impl Drop for AssistantStreamListener {
    fn drop(&mut self) {
        self.dispose();
    }
}
