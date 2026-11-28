//! Client plugin registration and Session paging seam.
//!
//! The TypeScript plugin contributes dictionaries, Definitions, the `stats`
//! conversation target, and one slot registration at order 40. Native Cordis
//! and conversation registries are owned by sibling lanes, so this module
//! expresses the exact contribution as typed data plus narrow service traits;
//! the host adapter performs the real registrations when those lanes land.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;

use super::contract::{ImageAttachmentRef, LoadOlderResult, StatsSnapshot};
use super::definition::{STAT_DEFINITIONS, StatsDefinitionDescriptor};
use super::locale::NS;
use super::snapshot_builder::{STATS_VIEW_DEFINITION, StatsViewDefinition};

/// Slot registration order of the Statistics tab.
pub const SLOT_ORDER: i32 = 40;
/// Slot id and conversation target of the Statistics tab.
pub const SLOT_ID: &str = "stats";
/// Snapshot hook key exposed to the injected component props.
pub const STATS_HOOK: &str = "stats";
/// Required client services in declaration order.
pub const INJECT: [&str; 4] = ["slots", "sessions", "uiConversation", "locale"];

/// Locale dictionary ids contributed by this plugin. The dictionaries
/// themselves belong to the locale migration unit.
pub const DICTIONARY_IDS: [&str; 8] = ["zh", "en", "ja", "de", "es", "fr", "pt", "ru"];

/// Static plugin registration plan.
#[derive(Clone, Debug, PartialEq)]
pub struct StatsPluginPlan {
    pub namespace: &'static str,
    pub dictionaries: Vec<&'static str>,
    pub definitions: Vec<StatsDefinitionDescriptor>,
    pub view: StatsViewDefinition,
    pub target: &'static str,
    pub slot_id: &'static str,
    pub slot_order: i32,
    pub hook: &'static str,
    pub inject: Vec<&'static str>,
}

/// Exact registration plan applied by `apply(ctx)` in the source package.
pub fn stats_plugin_plan() -> StatsPluginPlan {
    StatsPluginPlan {
        namespace: NS,
        dictionaries: DICTIONARY_IDS.to_vec(),
        definitions: STAT_DEFINITIONS.to_vec(),
        view: STATS_VIEW_DEFINITION,
        target: SLOT_ID,
        slot_id: SLOT_ID,
        slot_order: SLOT_ORDER,
        hook: STATS_HOOK,
        inject: INJECT.to_vec(),
    }
}

/// Minimal Session state needed by paging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatsSessionSnapshot {
    pub open_state: SessionOpenState,
    pub loading_older: bool,
    pub has_more: bool,
}

/// Session open lifecycle states relevant to paging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionOpenState {
    #[default]
    Opening,
    Open,
    Error,
}

impl StatsSessionSnapshot {
    fn settled(&self) -> bool {
        matches!(
            self.open_state,
            SessionOpenState::Open | SessionOpenState::Error
        )
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Narrow Session facade consumed by this plugin.
#[async_trait]
pub trait StatsSession: Send + Sync {
    fn snapshot(&self) -> StatsSessionSnapshot;
    fn subscribe(&self, listener: Box<dyn FnMut() + Send + Sync>) -> Box<dyn FnOnce() + Send>;
    async fn load_older(&self);
}

/// Narrow conversation-target facade consumed by the injected view.
pub trait StatsTarget: Send + Sync {
    fn snapshot(&self) -> Option<StatsSnapshot>;
    /// Monotonic publication identity. Immutable target snapshots change this
    /// value whenever the TypeScript hook would publish a new object reference.
    fn revision(&self) -> u64;
    fn subscribe(&self, listener: Box<dyn FnMut() + Send + Sync>) -> Box<dyn FnOnce() + Send>;
}

/// Narrow UI-conversation facade for prompt image URLs.
pub trait StatsImageStore: Send + Sync {
    fn image_url(&self, attachment: &ImageAttachmentRef) -> Option<String>;
}

/// Cancellation handle equivalent to the source `AbortController`.
#[derive(Clone, Debug)]
pub struct StatsLifecycle {
    aborted: Arc<Mutex<bool>>,
    notify: Arc<dsh_prelude::tokio::sync::Notify>,
}

impl Default for StatsLifecycle {
    fn default() -> Self {
        Self {
            aborted: Arc::new(Mutex::new(false)),
            notify: Arc::new(dsh_prelude::tokio::sync::Notify::new()),
        }
    }
}

impl StatsLifecycle {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn abort(&self) {
        if let Ok(mut value) = self.aborted.lock() {
            *value = true;
        }
        self.notify.notify_waiters();
    }
    pub fn aborted(&self) -> bool {
        self.aborted.lock().map(|value| *value).unwrap_or(true)
    }

    async fn wait_aborted(&self) {
        self.notify.notified().await;
    }
}

/// Resolve once the Session window has opened or failed, or the caller cancels.
pub async fn when_opened(session: &dyn StatsSession, lifecycle: &StatsLifecycle) {
    if session.snapshot().settled() || lifecycle.aborted() {
        return;
    }
    let (sender, mut receiver) = dsh_prelude::tokio::sync::mpsc::unbounded_channel::<()>();
    let sender = Arc::new(sender);
    let notify = {
        let sender = Arc::clone(&sender);
        move || {
            let _ = sender.send(());
        }
    };
    let cleanup = session.subscribe(Box::new(notify));
    while !session.snapshot().settled() && !lifecycle.aborted() {
        dsh_prelude::tokio::select! {
            received = receiver.recv() => {
                if received.is_none() { break; }
            }
            _ = lifecycle.wait_aborted() => {}
        }
    }
    cleanup();
}

/// State shared by all Statistics tab instances of one Session binding.
#[derive(Default)]
pub struct StatsBindingState {
    pub source: Option<StatsSnapshot>,
    pub page_pending: bool,
}

/// Plugin-instance state: the WeakMap pair in the source becomes explicit
/// binding-keyed ownership in Rust.
#[derive(Default)]
pub struct StatsPluginState {
    pub bindings: HashMap<String, StatsBindingState>,
}

impl StatsPluginState {
    pub fn binding(&mut self, session_id: &str) -> &mut StatsBindingState {
        self.bindings.entry(session_id.to_owned()).or_default()
    }
    pub fn remove_binding(&mut self, session_id: &str) {
        self.bindings.remove(session_id);
    }
    /// Start the single in-flight older-page request of one binding. A second
    /// caller must share/reuse the first request rather than paging twice.
    pub fn try_begin_page(&mut self, session_id: &str) -> bool {
        let state = self.binding(session_id);
        if state.page_pending {
            return false;
        }
        state.page_pending = true;
        true
    }

    /// Clear the in-flight marker in the page future's completion path.
    pub fn finish_page(&mut self, session_id: &str) {
        if let Some(state) = self.bindings.get_mut(session_id) {
            state.page_pending = false;
        }
    }
}

/// Load one older page exactly as the injected `loadOlder` closure does.
pub async fn load_older_once(
    session: &dyn StatsSession,
    target: &dyn StatsTarget,
    lifecycle: &StatsLifecycle,
) -> LoadOlderResult {
    let before_revision = target.revision();
    when_opened(session, lifecycle).await;
    if lifecycle.aborted() {
        return LoadOlderResult::Retry;
    }
    if session.snapshot().loading_older {
        return LoadOlderResult::Retry;
    }
    session.load_older().await;
    if target.revision() != before_revision {
        return LoadOlderResult::Grew;
    }
    if session.snapshot().has_more {
        LoadOlderResult::Retry
    } else {
        LoadOlderResult::Exhausted
    }
}

/// Injected services of one mounted Statistics tab.
pub struct StatsViewInjected<'a> {
    pub session: &'a dyn StatsSession,
    pub target: &'a dyn StatsTarget,
    pub images: &'a dyn StatsImageStore,
    pub lifecycle: StatsLifecycle,
}

impl<'a> StatsViewInjected<'a> {
    /// Create the injected props for one binding. The source mirrors the
    /// reference-equality snapshot hook by cloning only at explicit snapshots.
    pub fn new(
        session: &'a dyn StatsSession,
        target: &'a dyn StatsTarget,
        images: &'a dyn StatsImageStore,
    ) -> Self {
        Self {
            session,
            target,
            images,
            lifecycle: StatsLifecycle::new(),
        }
    }

    pub fn cancel(&self) {
        self.lifecycle.abort();
    }

    pub async fn load_older(&self) -> LoadOlderResult {
        load_older_once(self.session, self.target, &self.lifecycle).await
    }

    pub fn load_image(&self, attachment: &ImageAttachmentRef) -> Option<String> {
        self.images.image_url(attachment)
    }
}

/// Exact loud failure produced when a slot is injected for an unknown Session.
pub fn session_unavailable_error(session_id: &str) -> String {
    format!(r#"client-ui-stats: session "{session_id}" is unavailable"#)
}

/// Host entrypoint parity with `src/index.ts`: this package contributes no
/// host-side behavior. The function remains as the explicit native equivalent
/// rather than silently dropping that contract.
pub fn apply_host() {}

/// Bundle metadata parity with `tsdown.config.ts`: the client bundle external
/// is the generated type-only index path in the TypeScript artifact. Native
/// Rust has no bundler, but integration tests can still assert this migration
/// contract instead of retyping it at the composition boundary.
pub const CLIENT_BUNDLE_EXTERNALS: [&str; 1] = ["lib/types/index.js"];

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct FakeSession {
        snapshot: Mutex<StatsSessionSnapshot>,
        loads: AtomicUsize,
    }

    #[async_trait]
    impl StatsSession for FakeSession {
        fn snapshot(&self) -> StatsSessionSnapshot {
            *self.snapshot.lock().unwrap()
        }
        fn subscribe(&self, _listener: Box<dyn FnMut() + Send + Sync>) -> Box<dyn FnOnce() + Send> {
            Box::new(|| {})
        }
        async fn load_older(&self) {
            self.loads.fetch_add(1, Ordering::SeqCst);
            self.snapshot.lock().unwrap().has_more = false;
        }
    }

    struct FakeTarget {
        snapshot: Mutex<Option<StatsSnapshot>>,
        changed: AtomicBool,
    }
    impl StatsTarget for FakeTarget {
        fn snapshot(&self) -> Option<StatsSnapshot> {
            self.snapshot.lock().unwrap().clone()
        }
        fn revision(&self) -> u64 {
            usize::from(self.changed.load(Ordering::SeqCst)) as u64
        }
        fn subscribe(&self, _listener: Box<dyn FnMut() + Send + Sync>) -> Box<dyn FnOnce() + Send> {
            Box::new(|| {})
        }
    }

    #[test]
    fn registration_plan_matches_source_order() {
        let plan = stats_plugin_plan();
        assert_eq!(plan.slot_order, 40);
        assert_eq!(plan.definitions.len(), 6);
        assert_eq!(plan.inject, INJECT);
        assert_eq!(plan.dictionaries, DICTIONARY_IDS);
    }

    #[test]
    fn exhausted_only_after_no_growth_and_no_more_pages() {
        let session = FakeSession {
            snapshot: Mutex::new(StatsSessionSnapshot {
                open_state: SessionOpenState::Open,
                loading_older: false,
                has_more: true,
            }),
            loads: AtomicUsize::new(0),
        };
        let target = FakeTarget {
            snapshot: Mutex::new(None),
            changed: AtomicBool::new(false),
        };
        let result = dsh_prelude::futures::executor::block_on(load_older_once(
            &session,
            &target,
            &StatsLifecycle::new(),
        ));
        assert_eq!(result, LoadOlderResult::Exhausted);
        assert_eq!(session.loads.load(Ordering::SeqCst), 1);
    }
}
