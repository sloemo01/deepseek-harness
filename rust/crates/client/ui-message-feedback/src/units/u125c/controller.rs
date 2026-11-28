use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};

use dsh_prelude::async_trait;
use dsh_prelude::tokio::sync::Mutex;

use super::types::*;

/// Load state of the one list read that seeds every per-message control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageFeedbackStatus {
    Cold,
    Loading,
    Ready,
    Error,
}

/// Immutable view published to every per-message control in one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageFeedbackView {
    pub status: MessageFeedbackStatus,
    pub items: HashMap<MessageId, MessageFeedbackItem>,
    pub error: Option<String>,
}

impl Default for MessageFeedbackView {
    fn default() -> Self {
        Self {
            status: MessageFeedbackStatus::Cold,
            items: HashMap::new(),
            error: None,
        }
    }
}

/// Human-readable text for one business failure code.
pub fn describe(code: &str) -> String {
    match code {
        "session-not-found" => "this session is no longer persisted",
        "target-not-found" => "this message is not a persisted assistant message",
        "version-conflict" => "feedback changed elsewhere",
        "note-blank" => "a note must contain a non-whitespace character",
        "note-too-large" => "the note is too long",
        other => other,
    }
    .to_owned()
}

/// Narrow generated-remote facade. Transport errors and business failures use
/// the same stable error shape; version conflicts carry the authoritative item.
#[async_trait]
pub trait MessageFeedbackRemote: Send + Sync {
    async fn list(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<MessageFeedbackItem>, MessageFeedbackError>;
    async fn put(
        &self,
        session_id: &SessionId,
        message_id: &MessageId,
        rating: MessageFeedbackRating,
        entry: FeedbackRecord,
        if_version: Option<MessageFeedbackVersion>,
    ) -> Result<MessageFeedbackItem, MessageFeedbackError>;
    async fn delete(
        &self,
        session_id: &SessionId,
        message_id: &MessageId,
        if_version: MessageFeedbackVersion,
    ) -> Result<(), MessageFeedbackError>;
}

struct Shared {
    view: MessageFeedbackView,
    listeners: Vec<WeakListener>,
    disposed: bool,
}

type WeakListener = std::sync::Weak<dyn Fn() + Send + Sync>;

/// Per-session feedback object layer. Mutations serialize behind prior
/// mutations, so compare-and-set always uses the latest committed version.
pub struct MessageFeedbackController<R> {
    remote: Arc<R>,
    session_id: SessionId,
    shared: Arc<StdMutex<Shared>>,
    operation_tail: Arc<Mutex<()>>,
    load_tail: Arc<Mutex<()>>,
}

impl<R> Clone for MessageFeedbackController<R> {
    fn clone(&self) -> Self {
        Self {
            remote: Arc::clone(&self.remote),
            session_id: self.session_id.clone(),
            shared: Arc::clone(&self.shared),
            operation_tail: Arc::clone(&self.operation_tail),
            load_tail: Arc::clone(&self.load_tail),
        }
    }
}

impl<R: MessageFeedbackRemote> MessageFeedbackController<R> {
    pub fn new(remote: Arc<R>, session_id: impl Into<SessionId>) -> Self {
        Self {
            remote,
            session_id: session_id.into(),
            shared: Arc::new(StdMutex::new(Shared {
                view: MessageFeedbackView::default(),
                listeners: Vec::new(),
                disposed: false,
            })),
            operation_tail: Arc::new(Mutex::new(())),
            load_tail: Arc::new(Mutex::new(())),
        }
    }

    pub fn snapshot(&self) -> MessageFeedbackView {
        self.shared
            .lock()
            .expect("feedback view lock poisoned")
            .view
            .clone()
    }

    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> impl FnOnce() {
        let weak = Arc::downgrade(&listener);
        self.shared
            .lock()
            .expect("feedback view lock poisoned")
            .listeners
            .push(weak.clone());
        let shared = Arc::clone(&self.shared);
        move || {
            shared
                .lock()
                .expect("feedback view lock poisoned")
                .listeners
                .retain(|candidate| match (candidate.upgrade(), weak.upgrade()) {
                    (Some(candidate), Some(target)) => !Arc::ptr_eq(&candidate, &target),
                    _ => false,
                });
        }
    }

    /// Load once; a failed load stays retryable.
    pub async fn ensure(&self) -> MessageFeedbackActionResult {
        if self.snapshot().status == MessageFeedbackStatus::Ready {
            return Ok(());
        }
        self.refresh().await
    }

    /// Re-read the authoritative list. The load mutex collapses concurrent
    /// callers onto one wire read generation.
    pub async fn refresh(&self) -> MessageFeedbackActionResult {
        let _guard = self.load_tail.lock().await;
        self.publish_with(|view| {
            view.status = MessageFeedbackStatus::Loading;
            view.error = None;
        });
        match self.remote.list(&self.session_id).await {
            Ok(items) => {
                if self.disposed() {
                    return Ok(());
                }
                self.publish_with(|view| {
                    view.status = MessageFeedbackStatus::Ready;
                    view.items = items
                        .into_iter()
                        .map(|item| (item.message_id.clone(), item))
                        .collect();
                    view.error = None;
                });
                Ok(())
            }
            Err(error) => {
                if !self.disposed() {
                    self.publish_with(|view| {
                        view.status = MessageFeedbackStatus::Error;
                        view.error = Some(error.message.clone());
                    });
                }
                Err(error)
            }
        }
    }

    /// Re-read behind this session's queued mutations so a reconnect cannot
    /// resurrect a version an in-flight mutation already replaced.
    pub async fn resync(&self) -> MessageFeedbackActionResult {
        let _operation = self.operation_tail.lock().await;
        self.refresh().await
    }

    /// Create or replace feedback, replacing any prior note/category with
    /// exactly the supplied record.
    pub async fn rate(
        &self,
        message_id: &str,
        rating: MessageFeedbackRating,
        entry: FeedbackRecord,
    ) -> MessageFeedbackActionResult {
        let loaded = self.ensure().await;
        if let Err(error) = loaded {
            return Err(error);
        }
        if self.disposed() {
            return Err(disposed_error());
        }
        let _operation = self.operation_tail.lock().await;
        let observed = self.snapshot().items.get(message_id).cloned();
        match self
            .remote
            .put(
                &self.session_id,
                &message_id.to_owned(),
                rating,
                entry,
                observed.map(|item| item.version),
            )
            .await
        {
            Ok(item) => {
                self.commit(message_id, Some(item));
                Ok(())
            }
            Err(error) => {
                if error.code == "version-conflict" {
                    self.commit(message_id, error.current.clone());
                }
                Err(error.without_current())
            }
        }
    }

    /// Retract one matching committed rating. The serialized operation
    /// rechecks the current item and becomes a no-op when already changed.
    pub async fn retract(
        &self,
        message_id: &str,
        rating: MessageFeedbackRating,
    ) -> MessageFeedbackActionResult {
        let loaded = self.ensure().await;
        if let Err(error) = loaded {
            return Err(error);
        }
        if self.disposed() {
            return Err(disposed_error());
        }
        let _operation = self.operation_tail.lock().await;
        let Some(observed) = self.snapshot().items.get(message_id).cloned() else {
            return Ok(());
        };
        if observed.rating != rating {
            return Ok(());
        }
        match self
            .remote
            .delete(
                &self.session_id,
                &message_id.to_owned(),
                observed.version.clone(),
            )
            .await
        {
            Ok(()) => {
                self.commit(message_id, None);
                Ok(())
            }
            Err(error) => {
                if error.code == "version-conflict" {
                    self.commit(message_id, error.current.clone());
                }
                Err(error.without_current())
            }
        }
    }

    /// Drop subscribers and refuse further work when the owning fiber unloads.
    pub fn dispose(&self) {
        let mut shared = self.shared.lock().expect("feedback view lock poisoned");
        shared.disposed = true;
        shared.listeners.clear();
    }

    fn disposed(&self) -> bool {
        self.shared
            .lock()
            .expect("feedback view lock poisoned")
            .disposed
    }

    fn commit(&self, message_id: &str, item: Option<MessageFeedbackItem>) {
        self.publish_with(|view| {
            view.status = MessageFeedbackStatus::Ready;
            match item {
                Some(item) => {
                    view.items.insert(message_id.to_owned(), item);
                }
                None => {
                    view.items.remove(message_id);
                }
            }
            view.error = None;
        });
    }

    fn publish_with(&self, update: impl FnOnce(&mut MessageFeedbackView)) {
        let listeners = {
            let mut shared = self.shared.lock().expect("feedback view lock poisoned");
            if shared.disposed {
                return;
            }
            update(&mut shared.view);
            shared
                .listeners
                .retain(|listener| listener.upgrade().is_some());
            shared.listeners.clone()
        };
        for weak in listeners {
            if let Some(listener) = weak.upgrade() {
                listener();
            }
        }
    }
}

fn disposed_error() -> MessageFeedbackError {
    MessageFeedbackError::new("disposed", "feedback controller is disposed")
}

trait WithoutCurrent {
    fn without_current(self) -> Self;
}

impl WithoutCurrent for MessageFeedbackError {
    fn without_current(mut self) -> Self {
        self.current = None;
        self
    }
}
