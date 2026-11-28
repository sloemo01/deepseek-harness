use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use dsh_prelude::{
    anyhow::Result,
    async_trait,
    serde_json::{Map, Value},
};

use super::Subscription;

pub const WELCOME_NOTICE_SETTINGS_NAMESPACE: &str = "ui-settings-general";
pub const WELCOME_NOTICE_ACK_FIELD: &str = "welcomeNoticeVersion";
pub const WELCOME_NOTICE_VERSION: &str = "2026-09-28.1";

/// Malformed sections are unacknowledged rather than holding an earlier value.
pub fn decode_welcome_section(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(section) => section,
        _ => Map::new(),
    }
}

#[derive(Clone, Debug)]
pub enum WelcomeScopeSnapshot {
    Loading,
    Unavailable,
    Ready(Option<Value>),
}

type Listener = Arc<dyn Fn() + Send + Sync>;

/// Shared config form bound to ui-settings-general, including revision fencing
/// and recovery read on refusal. Expected refusals are state, not Result errors.
#[async_trait]
pub trait WelcomeSettingsScope: Send + Sync {
    fn snapshot(&self) -> WelcomeScopeSnapshot;
    fn subscribe(&self, listener: Listener) -> Subscription;
    async fn set(&self, field: &str, value: &str) -> Result<()>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WelcomeStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Saving,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WelcomeNoticeState {
    pub status: WelcomeStatus,
    pub acknowledged: bool,
    pub error: Option<&'static str>,
}

#[derive(Default)]
struct Inner {
    state: WelcomeNoticeState,
    saving: bool,
    follow_generation: u64,
    following: bool,
    scope_subscription: Option<Subscription>,
    listeners: BTreeMap<u64, Listener>,
    next_listener: u64,
}

/// One durable-source controller per Models plugin instance.
pub struct WelcomeNoticeStore {
    inner: Mutex<Inner>,
    scope: Arc<dyn WelcomeSettingsScope>,
}

impl WelcomeNoticeStore {
    pub fn new(scope: Arc<dyn WelcomeSettingsScope>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::default(),
            scope,
        })
    }

    pub fn snapshot(&self) -> WelcomeNoticeState {
        self.inner.lock().unwrap().state.clone()
    }

    pub fn subscribe(self: &Arc<Self>, listener: Listener) -> Subscription {
        let mut inner = self.inner.lock().unwrap();
        let id = inner.next_listener;
        inner.next_listener += 1;
        inner.listeners.insert(id, listener);
        let weak = Arc::downgrade(self);
        Subscription::new(move || {
            if let Some(store) = weak.upgrade() {
                store.inner.lock().unwrap().listeners.remove(&id);
            }
        })
    }

    /// Start following and publish the config form's current view.
    pub fn load(self: &Arc<Self>) {
        let generation = {
            let mut inner = self.inner.lock().unwrap();
            if !inner.following {
                inner.following = true;
                inner.follow_generation += 1;
                Some(inner.follow_generation)
            } else {
                None
            }
        };
        if let Some(generation) = generation {
            let weak = Arc::downgrade(self);
            let guard = self.scope.subscribe(Arc::new(move || {
                if let Some(store) = weak.upgrade() {
                    store.derive(Some(generation));
                }
            }));
            let mut inner = self.inner.lock().unwrap();
            if inner.following && inner.follow_generation == generation {
                inner.scope_subscription = Some(guard);
            }
        }
        self.derive(None);
    }

    pub fn dispose(&self) {
        let guard = {
            let mut inner = self.inner.lock().unwrap();
            inner.following = false;
            inner.scope_subscription.take()
        };
        drop(guard);
    }

    /// Record this copy version only when Continue is activated.
    /// Success is decided by the scope snapshot after settlement.
    pub async fn acknowledge(&self) -> Result<bool> {
        let listeners = {
            let mut inner = self.inner.lock().unwrap();
            if inner.saving {
                return Ok(false);
            }
            inner.saving = true;
            inner.state.status = WelcomeStatus::Saving;
            inner.state.error = None;
            listeners(&inner)
        };
        struct Saving<'a>(&'a Mutex<Inner>);
        impl Drop for Saving<'_> {
            fn drop(&mut self) {
                self.0.lock().unwrap().saving = false;
            }
        }
        let saving = Saving(&self.inner);
        notify(listeners);
        let result = self
            .scope
            .set(WELCOME_NOTICE_ACK_FIELD, WELCOME_NOTICE_VERSION)
            .await;
        drop(saving);
        result?;
        self.derive(None);
        let listeners = {
            let mut inner = self.inner.lock().unwrap();
            if inner.state.acknowledged {
                return Ok(true);
            }
            inner.state.status = WelcomeStatus::Error;
            inner.state.error = Some("the acknowledgement did not persist");
            self::listeners(&inner)
        };
        notify(listeners);
        Ok(false)
    }

    fn derive(&self, generation: Option<u64>) {
        let listeners = {
            let mut inner = self.inner.lock().unwrap();
            if inner.saving
                || generation
                    .is_some_and(|current| !inner.following || inner.follow_generation != current)
            {
                return;
            }
            let before = inner.state.clone();
            match self.scope.snapshot() {
                WelcomeScopeSnapshot::Loading => {
                    inner.state.status = WelcomeStatus::Loading;
                    inner.state.error = None;
                }
                WelcomeScopeSnapshot::Unavailable => {
                    inner.state.status = WelcomeStatus::Error;
                    inner.state.acknowledged = false;
                    inner.state.error = Some("welcome acknowledgement settings are unavailable");
                }
                WelcomeScopeSnapshot::Ready(section) => {
                    inner.state.status = WelcomeStatus::Ready;
                    inner.state.acknowledged = section
                        .as_ref()
                        .and_then(Value::as_object)
                        .and_then(|section| section.get(WELCOME_NOTICE_ACK_FIELD))
                        .and_then(Value::as_str)
                        == Some(WELCOME_NOTICE_VERSION);
                    inner.state.error = None;
                }
            }
            if before == inner.state {
                return;
            }
            listeners(&inner)
        };
        notify(listeners);
    }
}

fn listeners(inner: &Inner) -> Vec<Listener> {
    inner.listeners.values().cloned().collect()
}

fn notify(listeners: Vec<Listener>) {
    for listener in listeners {
        listener();
    }
}
