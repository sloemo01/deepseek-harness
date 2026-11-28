//! Chat presentation capabilities derived from detail mode, collapse timing,
//! and folded-reply preference (`client/presentation-policy.ts`).

use std::sync::Arc;

use dsh_client_store::units::u139b::ObservableSnapshot;

pub use crate::units::u115a::settings::{
    ChatPresentationPolicy, StepGrouping, presentation_policy_for,
};
use crate::units::u116a::chat_settings::{CollapseTiming, FoldedReplies, TranscriptViewMode};

/// Observable policy whose subscriptions fan out to all three preferences.
///
/// This is the narrow native counterpart of the TypeScript object returned by
/// `derivePresentationPolicy`; stores remain owned by their callers.
pub struct DerivedPresentationPolicy {
    mode: Arc<dyn ObservableSnapshot<TranscriptViewMode>>,
    collapse_timing: Arc<dyn ObservableSnapshot<CollapseTiming>>,
    folded_replies: Arc<dyn ObservableSnapshot<FoldedReplies>>,
}

impl DerivedPresentationPolicy {
    pub fn new(
        mode: Arc<dyn ObservableSnapshot<TranscriptViewMode>>,
        collapse_timing: Arc<dyn ObservableSnapshot<CollapseTiming>>,
        folded_replies: Arc<dyn ObservableSnapshot<FoldedReplies>>,
    ) -> Self {
        Self {
            mode,
            collapse_timing,
            folded_replies,
        }
    }
}

impl ObservableSnapshot<ChatPresentationPolicy> for DerivedPresentationPolicy {
    fn get_snapshot(&self) -> ChatPresentationPolicy {
        presentation_policy_for(
            self.mode.get_snapshot(),
            self.collapse_timing.get_snapshot(),
            self.folded_replies.get_snapshot(),
        )
    }

    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        let listener: Arc<dyn Fn() + Send + Sync> = Arc::from(listener);
        let unsub_mode = self.mode.subscribe(Box::new({
            let listener = Arc::clone(&listener);
            move || listener()
        }));
        let unsub_timing = self.collapse_timing.subscribe(Box::new({
            let listener = Arc::clone(&listener);
            move || listener()
        }));
        let unsub_replies = self.folded_replies.subscribe(Box::new({
            let listener = Arc::clone(&listener);
            move || listener()
        }));
        Box::new(move || {
            unsub_mode();
            unsub_timing();
            unsub_replies();
        })
    }
}

/// Combine live Host-backed preferences without owning their subscriptions.
pub fn derive_presentation_policy(
    mode: Arc<dyn ObservableSnapshot<TranscriptViewMode>>,
    collapse_timing: Arc<dyn ObservableSnapshot<CollapseTiming>>,
    folded_replies: Arc<dyn ObservableSnapshot<FoldedReplies>>,
) -> DerivedPresentationPolicy {
    DerivedPresentationPolicy::new(mode, collapse_timing, folded_replies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u116a::chat_settings::{CollapseTiming, FoldedReplies, TranscriptViewMode};
    use dsh_client_store::units::u139b::{FlushMode, SnapshotStore};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn store<T>(value: T) -> Arc<SnapshotStore<T>>
    where
        T: Clone
            + dsh_prelude::serde::Serialize
            + dsh_prelude::serde::de::DeserializeOwned
            + Send
            + Sync
            + 'static,
    {
        Arc::new(SnapshotStore::new(value, FlushMode::Sync, None))
    }

    #[test]
    fn derived_policy_composes_all_three_preferences() {
        let mode = store(TranscriptViewMode::Standard);
        let timing = store(CollapseTiming::Completion);
        let replies = store(FoldedReplies::All);
        let policy = derive_presentation_policy(mode.clone(), timing.clone(), replies.clone());
        assert_eq!(policy.get_snapshot().step_grouping, StepGrouping::Collapsed);
        mode.set(TranscriptViewMode::Verbose);
        timing.set(CollapseTiming::NextInput);
        replies.set(FoldedReplies::Final);
        let next = policy.get_snapshot();
        assert_eq!(next.mode, TranscriptViewMode::Verbose);
        assert_eq!(next.collapse_timing, CollapseTiming::NextInput);
        assert_eq!(next.folded_replies, FoldedReplies::Final);
        assert!(!next.fold_completed_turns);
    }

    #[test]
    fn derived_policy_subscribes_to_every_source() {
        let mode = store(TranscriptViewMode::Standard);
        let timing = store(CollapseTiming::Completion);
        let replies = store(FoldedReplies::All);
        let policy = derive_presentation_policy(mode.clone(), timing.clone(), replies.clone());
        let calls = Arc::new(AtomicUsize::new(0));
        let unsubscribe = policy.subscribe(Box::new({
            let calls = Arc::clone(&calls);
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
            }
        }));
        mode.set(TranscriptViewMode::Compact);
        timing.set(CollapseTiming::NextInput);
        replies.set(FoldedReplies::Final);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        unsubscribe();
    }
}
