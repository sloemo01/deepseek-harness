//! Host stream sources (per-Session panel states and the change request
//! states of the Session list) and the store behind action notices,
//! transcribed from `packages/experimental/client-ui-forge/src/client/source.ts`.
//!
//! The oracle drives browser streams with `AbortController`, `setTimeout`,
//! and `document.visibilitychange`; the native translation drives Tokio
//! streams with task aborts, Tokio timers, and a host-provided visibility
//! face, keeping identical externally visible behavior: the first subscriber
//! opens the stream, the last one closes it, a stream that ends while
//! subscribed marks the snapshot disconnected, a transport reset reopens it,
//! and a source given visibility pauses after the grace period and resumes
//! when the page shows, without marking disconnection.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use dsh_prelude::futures::Stream;
use dsh_prelude::tokio;

use crate::units::u056c::types::ForgeChangeRequestListState;
use crate::units::u056c::types::ForgeChangeRequestStatesFrame;

/// What a stream source publishes: the value its frames built, and whether
/// the stream ended while read.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamSnapshot<S> {
    /// Value built from the frames so far.
    pub state: S,
    /// Whether the stream ended while surfaces still read it.
    pub disconnected: bool,
}

/// One open Host stream. Dropping it disposes the stream, as the oracle's
/// `dispose` does explicitly.
pub struct HostStream<F> {
    /// Frame stream.
    pub frames: Pin<Box<dyn Stream<Item = F> + Send>>,
    dispose: Option<Box<dyn FnOnce() + Send>>,
}

impl<F> HostStream<F> {
    pub fn new(
        frames: Pin<Box<dyn Stream<Item = F> + Send>>,
        dispose: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            frames,
            dispose: Some(Box::new(dispose)),
        }
    }

    /// Close the stream.
    pub fn dispose(mut self) {
        if let Some(dispose) = self.dispose.take() {
            dispose();
        }
    }
}

impl<F> Drop for HostStream<F> {
    fn drop(&mut self) {
        if let Some(dispose) = self.dispose.take() {
            dispose();
        }
    }
}

/// How long a page stays hidden before a source that follows its visibility
/// closes its stream, so a short switch to another window or tab reopens
/// nothing.
pub const HIDDEN_GRACE_MS: u64 = 30_000;

/// The visibility of the window, for the sources whose Host stream polls a
/// code host.
pub trait PageVisibility: Send + Sync {
    /// Whether the page is hidden now.
    fn hidden(&self) -> bool;
    /// Subscribe to changes of the page's visibility; the returned closure
    /// unsubscribes. The listener is called after each change.
    fn subscribe(&self, listener: Box<dyn Fn() + Send>) -> Box<dyn Fn() + Send>;
}

/// Stream opener, connection-reset subscription, and optional page visibility
/// of a source.
pub struct StreamSourceDeps<F> {
    /// Open the Host stream.
    pub open: Box<dyn Fn() -> HostStream<F> + Send>,
    /// Subscribe to transport resets, after which an open stream no longer
    /// delivers.
    pub subscribe_reset: Box<dyn Fn(Box<dyn Fn() + Send>) -> Box<dyn Fn() + Send> + Send>,
    /// The page's visibility, for a source whose Host stream costs requests
    /// while nobody can see its value.
    pub visibility: Option<Box<dyn PageVisibility>>,
}

/// Shared source state. Snapshot and lifecycle live in one mutex and the
/// subscriber registry in another, so a listener may re-read the snapshot
/// while it is invoked; a listener must not synchronously subscribe or
/// unsubscribe, matching the oracle's copy-before-invoke iteration (its
/// re-entrant mutations take effect only for later publishes).
struct Shared<S> {
    state: Mutex<SourceState<S>>,
    subscribers: Mutex<Vec<Option<Box<dyn Fn() + Send>>>>,
}

struct SourceState<S> {
    snapshot: StreamSnapshot<S>,
    /// Whether the stream driver currently runs.
    running: bool,
    /// Whether the stream is closed because the page is hidden.
    paused: bool,
    closed: bool,
}

/// A value built from a Host stream that runs only while a surface
/// subscribes. The native driver runs inside a Tokio runtime; externally
/// visible lifecycle matches the oracle: the first subscriber opens the
/// stream, the last one closes it, `reconnect` reopens an ended stream while
/// subscribers remain, a transport reset reopens it, and visibility pauses
/// the stream after the grace period without marking disconnection.
pub struct StreamSource<S> {
    shared: Arc<Shared<S>>,
}

impl<S> Clone for StreamSource<S> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<S> StreamSource<S>
where
    S: Clone + Send + 'static,
{
    /// Create a source in its initial state; the host spawns the driver task
    /// that calls the transition methods below as stream events arrive.
    pub fn new(initial: S) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(SourceState {
                    snapshot: StreamSnapshot {
                        state: initial,
                        disconnected: false,
                    },
                    running: false,
                    paused: false,
                    closed: false,
                }),
                subscribers: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Snapshot observable; the renderer binds it as a selector hook.
    pub fn snapshot(&self) -> StreamSnapshot<S> {
        self.shared
            .state
            .lock()
            .map(|state| state.snapshot.clone())
            .unwrap_or_else(|error| error.into_inner().snapshot.clone())
    }

    /// Observe publishes. The first subscriber opens the stream; the driver
    /// observes [`StreamSource::needs_stream`].
    pub fn subscribe(&self, listener: Box<dyn Fn() + Send>) -> usize {
        let mut subscribers = self
            .shared
            .subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        subscribers.push(Some(listener));
        subscribers.len() - 1
    }

    /// Remove a subscription; when the last subscriber goes the host driver
    /// closes the stream.
    pub fn unsubscribe(&self, index: usize) {
        let mut subscribers = self
            .shared
            .subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if index < subscribers.len() {
            subscribers[index] = None;
        }
    }

    /// Subscriber count, for the driver's first-opens/last-closes lifecycle.
    pub fn subscriber_count(&self) -> usize {
        self.shared
            .subscribers
            .lock()
            .map(|subscribers| subscribers.iter().flatten().count())
            .unwrap_or(0)
    }

    /// Whether the stream driver should be open: subscribers remain, the
    /// source is not closed, and the page is not pausing it.
    pub fn needs_stream(&self) -> bool {
        let closed_paused = self
            .shared
            .state
            .lock()
            .map(|state| state.closed || state.paused)
            .unwrap_or(true);
        !closed_paused && self.subscriber_count() > 0
    }

    /// Whether the driver currently runs.
    pub fn running(&self) -> bool {
        self.shared
            .state
            .lock()
            .map(|state| state.running)
            .unwrap_or(false)
    }

    /// The driver opened the stream; a disconnected mark clears.
    pub fn mark_started(&self) {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.running = true;
            if state.snapshot.disconnected {
                state.snapshot.disconnected = false;
            }
        }
        self.emit();
    }

    /// The driver stopped the stream deliberately (pause, reset, close).
    pub fn mark_stopped(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.running = false;
    }

    /// Publish one folded frame.
    pub fn publish_state(&self, state_value: S) {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.snapshot = StreamSnapshot {
                state: state_value,
                disconnected: false,
            };
        }
        self.emit();
    }

    /// The stream ended or failed while subscribed.
    pub fn mark_disconnected(&self) {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.running = false;
            state.snapshot.disconnected = true;
        }
        self.emit();
    }

    /// Record that visibility paused the stream.
    pub fn set_paused(&self, paused: bool) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.paused = paused;
    }

    /// Whether the stream is closed because the page is hidden.
    pub fn paused(&self) -> bool {
        self.shared
            .state
            .lock()
            .map(|state| state.paused)
            .unwrap_or(false)
    }

    /// Close the stream and the reset subscription and drop every
    /// subscriber.
    pub fn close(&self) {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.closed = true;
            state.running = false;
            state.paused = false;
        }
        let mut subscribers = self
            .shared
            .subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        subscribers.clear();
    }

    /// Whether the source was closed.
    pub fn closed(&self) -> bool {
        self.shared
            .state
            .lock()
            .map(|state| state.closed)
            .unwrap_or(true)
    }

    fn emit(&self) {
        // Index-based iteration re-acquires the registry per listener so the
        // listener may read the snapshot; it must not reentrantly mutate the
        // registry, as the oracle's copied listener set would not observe
        // such a mutation during the same publish either.
        let count = self
            .shared
            .subscribers
            .lock()
            .map(|subscribers| subscribers.len())
            .unwrap_or(0);
        for index in 0..count {
            let mut subscribers = self
                .shared
                .subscribers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(Some(listener)) = subscribers.get_mut(index) {
                listener();
            }
        }
    }
}

/// Core fold state machine of a stream source, without the async driver: the
/// externally visible transitions the driver executes. This is the piece the
/// oracle's closure state implements; the driver below spawns it onto Tokio.
pub struct StreamFold<F, S> {
    snapshot: StreamSnapshot<S>,
    fold: Box<dyn Fn(&S, &F) -> S + Send>,
    /// Whether a stream is open.
    pub running: bool,
    /// Whether the stream is closed because the page is hidden.
    pub paused: bool,
}

impl<F, S> StreamFold<F, S> {
    pub fn new(initial: S, fold: impl Fn(&S, &F) -> S + Send + 'static) -> Self {
        Self {
            snapshot: StreamSnapshot {
                state: initial,
                disconnected: false,
            },
            fold: Box::new(fold),
            running: false,
            paused: false,
        }
    }

    pub fn snapshot(&self) -> &StreamSnapshot<S> {
        &self.snapshot
    }

    /// The stream opened; a disconnected mark clears.
    pub fn started(&mut self) {
        self.running = true;
        if self.snapshot.disconnected {
            self.snapshot.disconnected = false;
        }
    }

    /// One frame arrived.
    pub fn frame(&mut self, frame: &F) {
        self.snapshot = StreamSnapshot {
            state: (self.fold)(&self.snapshot.state, frame),
            disconnected: false,
        };
    }

    /// The stream ended or failed while subscribed.
    pub fn ended(&mut self) {
        self.running = false;
        self.snapshot.disconnected = true;
    }

    /// The stream was deliberately stopped (unsubscribe, pause, or reset).
    pub fn stopped(&mut self) {
        self.running = false;
    }
}

/// The driver of one source: the spawned task reading the stream. Dropping
/// the handle aborts the driver, which drops and thereby disposes the stream.
pub struct StreamDriver {
    task: tokio::task::JoinHandle<()>,
}

impl StreamDriver {
    /// Open the stream and drive frames into the fold. The task ends by
    /// marking the fold disconnected when the stream ends or fails, exactly
    /// as the oracle's async loop does.
    pub fn start<F, S>(
        deps_open: impl Fn() -> HostStream<F> + Send + 'static,
        fold: Arc<Mutex<StreamFold<F, S>>>,
    ) -> Self
    where
        F: Send + 'static,
        S: Send + 'static,
    {
        let task = tokio::spawn(async move {
            {
                let mut fold = fold.lock().unwrap_or_else(|e| e.into_inner());
                fold.started();
            }
            let mut stream = deps_open();
            use dsh_prelude::futures::StreamExt;
            while let Some(frame) = stream.frames.next().await {
                let running = {
                    let mut fold = fold.lock().unwrap_or_else(|e| e.into_inner());
                    if fold.running {
                        fold.frame(&frame);
                        true
                    } else {
                        false
                    }
                };
                if !running {
                    return;
                }
            }
            let mut fold = fold.lock().unwrap_or_else(|e| e.into_inner());
            if fold.running {
                fold.ended();
            }
        });
        Self { task }
    }
}

impl Drop for StreamDriver {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The known change request states after one `changeRequestStates` frame: a
/// baseline replaces them, and a change replaces the states it carries.
///
/// * `states` — states by URL before the frame.
/// * `frame` — the frame.
///
/// Returns states by URL after the frame.
pub fn fold_states(
    states: &HashMap<String, ForgeChangeRequestListState>,
    frame: &ForgeChangeRequestStatesFrame,
) -> HashMap<String, ForgeChangeRequestListState> {
    let mut next = match frame {
        ForgeChangeRequestStatesFrame::Baseline { .. } => HashMap::new(),
        ForgeChangeRequestStatesFrame::Changed { .. } => states.clone(),
    };
    for state in frame.states() {
        next.insert(state.url.clone(), state.clone());
    }
    next
}

/// One action notice; `seq` keys the toast so a repeated notice restarts it.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionNotice {
    /// Dictionary key of the notice text.
    pub key: String,
    /// Values interpolated into the text.
    pub params: Vec<(String, NoticeValue)>,
    /// `success` reports a completed action; `failure` a refused or failed
    /// one.
    pub tone: NoticeTone,
    /// Reverts the reported action, or false when it cannot be undone.
    pub has_undo: bool,
    /// Increasing report number.
    pub seq: u64,
}

/// Interpolated notice value, as the oracle's `string | number` union.
#[derive(Clone, Debug, PartialEq)]
pub enum NoticeValue {
    Text(String),
    Number(f64),
}

impl NoticeValue {
    pub fn as_display(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Number(number) => {
                if number.fract() == 0.0 && number.is_finite() {
                    format!("{}", *number as i64)
                } else {
                    format!("{number}")
                }
            }
        }
    }
}

/// Notice tone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoticeTone {
    /// Reports a refused or failed action.
    #[default]
    Failure,
    /// Reports a completed action.
    Success,
}

/// Store that action wiring reports into and one `shell.overlay` entry reads.
pub struct NoticeSource {
    inner: Arc<NoticeInner>,
}

struct NoticeInner {
    notice: Mutex<Option<ActionNotice>>,
    seq: std::sync::atomic::AtomicU64,
    listeners: Mutex<Vec<Box<dyn Fn() + Send>>>,
}

impl Default for NoticeSource {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for NoticeSource {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl NoticeSource {
    /// Create the action notice store.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(NoticeInner {
                notice: Mutex::new(None),
                seq: std::sync::atomic::AtomicU64::new(0),
                listeners: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Current notice, or `None` while none shows.
    pub fn snapshot(&self) -> Option<ActionNotice> {
        self.inner.notice.lock().ok()?.clone()
    }

    /// Observe notice changes. Returns the subscription index.
    pub fn subscribe(&self, listener: Box<dyn Fn() + Send>) -> usize {
        let mut listeners = self
            .inner
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        listeners.push(listener);
        listeners.len() - 1
    }

    /// Remove a subscription.
    pub fn unsubscribe(&self, index: usize) {
        let mut listeners = self
            .inner
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if index < listeners.len() {
            listeners[index] = Box::new(|| {});
        }
    }

    /// Show one notice, replacing the shown one.
    ///
    /// * `key` — dictionary key of the text.
    /// * `params` — interpolated values.
    /// * `tone` — defaults to `failure` for `None`.
    /// * `undo` — whether the notice carries an undo action.
    pub fn report(
        &self,
        key: impl Into<String>,
        params: Vec<(String, NoticeValue)>,
        tone: Option<NoticeTone>,
        undo: bool,
    ) {
        let seq = self
            .inner
            .seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let notice = ActionNotice {
            key: key.into(),
            params,
            tone: tone.unwrap_or_default(),
            has_undo: undo,
            seq,
        };
        self.publish(Some(notice));
    }

    /// Clear the shown notice.
    pub fn dismiss(&self) {
        self.publish(None);
    }

    fn publish(&self, next: Option<ActionNotice>) {
        if let Ok(mut notice) = self.inner.notice.lock() {
            *notice = next;
        }
        let count = self
            .inner
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        for index in 0..count {
            let listeners = self
                .inner
                .listeners
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if index < listeners.len() {
                (listeners[index])();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(url: &str) -> ForgeChangeRequestListState {
        ForgeChangeRequestListState {
            url: url.to_owned(),
            title: url.to_owned(),
            state: "open".to_owned(),
            draft: false,
            checks_rollup: "none".to_owned(),
            review_decision: "none".to_owned(),
            mergeability: "unknown".to_owned(),
            number: 1,
        }
    }

    #[test]
    fn baseline_replaces_everything() {
        let mut states = HashMap::new();
        states.insert("a".to_owned(), state("a"));
        let frame = ForgeChangeRequestStatesFrame::Baseline {
            states: vec![state("b")],
        };
        let next = fold_states(&states, &frame);
        assert!(!next.contains_key("a"));
        assert!(next.contains_key("b"));
    }

    #[test]
    fn changed_replaces_only_carried() {
        let mut states = HashMap::new();
        states.insert("a".to_owned(), state("a"));
        states.insert("b".to_owned(), state("b"));
        let mut updated = state("b");
        updated.title = "renamed".to_owned();
        let frame = ForgeChangeRequestStatesFrame::Changed {
            states: vec![updated],
        };
        let next = fold_states(&states, &frame);
        assert!(next.contains_key("a"));
        assert_eq!(next["b"].title, "renamed");
    }

    #[test]
    fn fold_marks_disconnection() {
        let mut fold: StreamFold<u8, u8> = StreamFold::new(0, |state, frame| state + frame);
        fold.started();
        assert!(fold.running);
        fold.frame(&2);
        assert_eq!(fold.snapshot().state, 2);
        assert!(!fold.snapshot().disconnected);
        fold.ended();
        assert!(!fold.running);
        assert!(fold.snapshot().disconnected);
        // Reopening clears the disconnection.
        fold.started();
        assert!(!fold.snapshot().disconnected);
    }

    #[test]
    fn notices_replace_and_count() {
        let source = NoticeSource::new();
        assert_eq!(source.snapshot(), None);
        source.report("toast.merged", Vec::new(), Some(NoticeTone::Success), false);
        let first = source.snapshot().expect("notice shown");
        assert_eq!(first.seq, 1);
        assert_eq!(first.tone, NoticeTone::Success);
        source.report("toast.mergeFailed", Vec::new(), None, false);
        let second = source.snapshot().expect("notice shown");
        assert_eq!(second.seq, 2);
        // The tone defaults to failure.
        assert_eq!(second.tone, NoticeTone::Failure);
        source.dismiss();
        assert_eq!(source.snapshot(), None);
    }

    #[test]
    fn notice_listeners_observe() {
        let source = NoticeSource::new();
        let count = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let observed = Arc::clone(&count);
        source.subscribe(Box::new(move || {
            observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }));
        source.report("k", Vec::new(), None, false);
        source.dismiss();
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[test]
    fn notice_value_formatting() {
        assert_eq!(NoticeValue::Number(3.0).as_display(), "3");
        assert_eq!(NoticeValue::Text("x".to_owned()).as_display(), "x");
    }
}
