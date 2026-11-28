//! Performance detail preference, live immediately and reconciled with accepted Host settings.

use std::sync::Arc;

use crate::units::u115a::settings::{ChatSettings, PerformanceUsageMode};
use crate::units::u126a::state::{ObservableValue, SnapshotStore};

/// Narrow Host settings-form facade. The settings lane owns persistence and
/// asynchronous write batching; Chat requires only reads, invalidation, and one
/// field write.
pub trait ChatSettingsForm: Send + Sync {
    fn snapshot(&self) -> ChatSettings;
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send>;
    fn set_performance_usage(&self, mode: PerformanceUsageMode);
}

/// Shared live preference for the settings row and chat statistics.
pub struct PerformanceUsagePolicy {
    /// Current choice, reconciled with accepted Host settings when available.
    pub mode: Arc<SnapshotStore<PerformanceUsageMode>>,
    host: Arc<dyn ChatSettingsForm>,
    unsubscribe: Option<Box<dyn FnOnce() + Send>>,
}

impl PerformanceUsagePolicy {
    pub fn new(host: Arc<dyn ChatSettingsForm>) -> Self {
        let mode = Arc::new(SnapshotStore::new(host.snapshot().performance_usage));
        let weak_mode = Arc::downgrade(&mode);
        let weak_host = Arc::downgrade(&host);
        let unsubscribe = host.subscribe(Box::new(move || {
            let (Some(mode), Some(host)) = (weak_mode.upgrade(), weak_host.upgrade()) else {
                return;
            };
            mode.set(host.snapshot().performance_usage);
        }));
        let mut policy = Self {
            mode,
            host,
            unsubscribe: Some(unsubscribe),
        };
        policy.reconcile();
        policy
    }

    /// Re-read the accepted Host value after a form invalidation.
    pub fn reconcile(&mut self) {
        self.mode.set(self.host.snapshot().performance_usage);
    }

    /// Publish a choice immediately and queue its Host write.
    pub fn set_mode(&mut self, mode: PerformanceUsageMode) {
        if mode == self.mode.snapshot() {
            return;
        }
        self.mode.set(mode);
        self.host.set_performance_usage(mode);
    }
}

impl Drop for PerformanceUsagePolicy {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Form {
        value: Mutex<ChatSettings>,
    }

    impl ChatSettingsForm for Form {
        fn snapshot(&self) -> ChatSettings {
            self.value.lock().unwrap().clone()
        }
        fn subscribe(&self, _listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send> {
            Box::new(|| {})
        }
        fn set_performance_usage(&self, mode: PerformanceUsageMode) {
            self.value.lock().unwrap().performance_usage = mode;
        }
    }

    #[test]
    fn choice_is_live_immediately_and_written_to_host() {
        let form = Arc::new(Form {
            value: Mutex::new(ChatSettings::default()),
        });
        let mut policy = PerformanceUsagePolicy::new(form.clone());
        policy.set_mode(PerformanceUsageMode::Compact);
        assert_eq!(policy.mode.snapshot(), PerformanceUsageMode::Compact);
        assert_eq!(
            form.snapshot().performance_usage,
            PerformanceUsageMode::Compact
        );
    }
}
