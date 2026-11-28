//! Independent work-details preferences backed by the Host configuration form
//! (`client/transcript-view.ts`).

use std::sync::{Arc, Mutex, Weak};

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};

use crate::units::u116a::chat_settings::{
    COLLAPSE_TIMING_FIELD, ChatSettings, CollapseTiming, DEFAULT_COLLAPSE_TIMING,
    DEFAULT_FOLDED_REPLIES, DEFAULT_TRANSCRIPT_VIEW_MODE, FOLDED_REPLIES_FIELD, FoldedReplies,
    TRANSCRIPT_VIEW_FIELD, TranscriptViewMode,
};

/// Host configuration facade consumed by the native transcript policy.
///
/// The settings-controller integration owns the durable implementation. `set`
/// is intentionally synchronous at this facade boundary; implementations may
/// queue their asynchronous Host write exactly as the TypeScript fire-and-forget
/// promise does.
pub trait ChatConfigForm: Send + Sync + 'static {
    /// Latest accepted Chat section; `None` means Host settings have not arrived.
    fn chat_settings(&self) -> Option<ChatSettings>;
    /// Persist one field using its exact durable string value.
    fn set_field(&self, field: &'static str, value: &'static str);
    /// Observe accepted-value changes.
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync>;
}

type Store<T> = SnapshotStore<T>;

fn snapshot_store<T>(initial: T) -> Store<T>
where
    T: Clone
        + dsh_prelude::serde::Serialize
        + dsh_prelude::serde::de::DeserializeOwned
        + Send
        + Sync
        + 'static,
{
    SnapshotStore::new(initial, FlushMode::Sync, None)
}

struct TranscriptViewInner {
    default_mode: TranscriptViewMode,
    mode: Store<TranscriptViewMode>,
    collapse_timing: Store<CollapseTiming>,
    folded_replies: Store<FoldedReplies>,
}

impl TranscriptViewInner {
    fn new(default_mode: TranscriptViewMode) -> Self {
        Self {
            default_mode,
            mode: snapshot_store(default_mode),
            collapse_timing: snapshot_store(DEFAULT_COLLAPSE_TIMING),
            folded_replies: snapshot_store(DEFAULT_FOLDED_REPLIES),
        }
    }

    /// Adopt the latest accepted Host section without writing it back.
    fn adopt(&self, section: &ChatSettings) {
        let mode =
            TranscriptViewMode::parse_saved(section.transcript_view.as_deref(), self.default_mode);
        if self.mode.get_snapshot() != mode {
            self.mode.set(mode);
        }
        let timing = section.collapse_timing.unwrap_or(DEFAULT_COLLAPSE_TIMING);
        if self.collapse_timing.get_snapshot() != timing {
            self.collapse_timing.set(timing);
        }
        let replies = section.folded_replies.unwrap_or(DEFAULT_FOLDED_REPLIES);
        if self.folded_replies.get_snapshot() != replies {
            self.folded_replies.set(replies);
        }
    }
}

/// Live work-details preference consumed by Chat and its Settings row.
pub struct TranscriptViewPolicy<H: ChatConfigForm> {
    host: Arc<H>,
    inner: Arc<TranscriptViewInner>,
    unsubscribe: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl<H: ChatConfigForm> TranscriptViewPolicy<H> {
    /// Create the policy and synchronously adopt any already accepted Host value.
    pub fn new(host: Arc<H>) -> Self {
        Self::with_default_mode(host, DEFAULT_TRANSCRIPT_VIEW_MODE)
    }

    /// Create the policy with a client-specific default mode.
    pub fn with_default_mode(host: Arc<H>, default_mode: TranscriptViewMode) -> Self {
        let inner = Arc::new(TranscriptViewInner::new(default_mode));
        let weak: Weak<TranscriptViewInner> = Arc::downgrade(&inner);
        let subscription_host = Arc::clone(&host);
        let unsubscribe = host.subscribe(Box::new(move || {
            let Some(inner) = weak.upgrade() else { return };
            if let Some(section) = subscription_host.chat_settings() {
                inner.adopt(&section);
            }
        }));
        if let Some(section) = host.chat_settings() {
            inner.adopt(&section);
        }
        Self {
            host,
            inner,
            unsubscribe: Mutex::new(Some(unsubscribe)),
        }
    }

    /// Reactive current mode, including the client default before Host settings arrive.
    pub fn mode(&self) -> &Store<TranscriptViewMode> {
        &self.inner.mode
    }

    /// Reactive collapse timing, defaulting to completion until Host settings arrive.
    pub fn collapse_timing(&self) -> &Store<CollapseTiming> {
        &self.inner.collapse_timing
    }

    /// Reactive folded-reply choice, keeping every reply until Host settings arrive.
    pub fn folded_replies(&self) -> &Store<FoldedReplies> {
        &self.inner.folded_replies
    }

    /// Publish and persist one explicit user choice.
    pub fn set_mode(&self, mode: TranscriptViewMode) {
        if self.inner.mode.get_snapshot() == mode {
            return;
        }
        self.inner.mode.set(mode);
        self.host.set_field(TRANSCRIPT_VIEW_FIELD, mode.as_str());
    }

    /// Publish and persist collapse timing without changing the work-details mode.
    pub fn set_collapse_timing(&self, timing: CollapseTiming) {
        if self.inner.collapse_timing.get_snapshot() == timing {
            return;
        }
        self.inner.collapse_timing.set(timing);
        self.host.set_field(COLLAPSE_TIMING_FIELD, timing.as_str());
    }

    /// Publish and persist which Assistant replies stay visible in a folded Turn.
    pub fn set_folded_replies(&self, replies: FoldedReplies) {
        if self.inner.folded_replies.get_snapshot() == replies {
            return;
        }
        self.inner.folded_replies.set(replies);
        self.host.set_field(FOLDED_REPLIES_FIELD, replies.as_str());
    }

    /// Re-read the accepted Host section. Host subscriptions normally make this
    /// unnecessary; it is exposed for integration adapters that poll settings.
    pub fn adopt(&self) {
        if let Some(section) = self.host.chat_settings() {
            self.inner.adopt(&section);
        }
    }

    /// Release the accepted-value subscription.
    pub fn dispose(&self) {
        if let Some(unsubscribe) = self
            .unsubscribe
            .lock()
            .expect("transcript policy subscription poisoned")
            .take()
        {
            unsubscribe();
        }
    }
}

impl<H: ChatConfigForm> Drop for TranscriptViewPolicy<H> {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u116a::chat_settings::LEGACY_EXPANDED_TRANSCRIPT_VIEW_MODE;
    use std::collections::HashMap;

    struct MemoryForm {
        section: Mutex<Option<ChatSettings>>,
        writes: Mutex<HashMap<&'static str, &'static str>>,
    }

    impl ChatConfigForm for MemoryForm {
        fn chat_settings(&self) -> Option<ChatSettings> {
            self.section.lock().unwrap().clone()
        }
        fn set_field(&self, field: &'static str, value: &'static str) {
            self.writes.lock().unwrap().insert(field, value);
        }
        fn subscribe(&self, _listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
            Box::new(|| {})
        }
    }

    #[test]
    fn legacy_saved_mode_reads_as_detailed_but_new_writes_use_current_modes() {
        let form = Arc::new(MemoryForm {
            section: Mutex::new(Some(ChatSettings {
                transcript_view: Some(LEGACY_EXPANDED_TRANSCRIPT_VIEW_MODE.to_owned()),
                ..ChatSettings::default()
            })),
            writes: Mutex::new(HashMap::new()),
        });
        let policy = TranscriptViewPolicy::new(form.clone());
        assert_eq!(policy.mode().get_snapshot(), TranscriptViewMode::Detailed);
        policy.set_mode(TranscriptViewMode::Compact);
        assert_eq!(
            form.writes.lock().unwrap().get(TRANSCRIPT_VIEW_FIELD),
            Some(&"compact")
        );
    }

    #[test]
    fn setters_publish_before_persisting() {
        let form = Arc::new(MemoryForm {
            section: Mutex::new(None),
            writes: Mutex::new(HashMap::new()),
        });
        let policy = TranscriptViewPolicy::new(form);
        policy.set_collapse_timing(CollapseTiming::NextInput);
        policy.set_folded_replies(FoldedReplies::Final);
        assert_eq!(
            policy.collapse_timing().get_snapshot(),
            CollapseTiming::NextInput
        );
        assert_eq!(policy.folded_replies().get_snapshot(), FoldedReplies::Final);
    }
}
