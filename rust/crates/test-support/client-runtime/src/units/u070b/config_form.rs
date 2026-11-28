//! In-memory settings transport test double.

use std::sync::{Arc, Mutex};

use super::core::{Listener, SnapshotStore, Subscription};

/// Settings scope snapshot mirrored from the production settings face.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigFormSnapshot<T> {
    pub status: ConfigFormStatus,
    pub value: Option<T>,
    pub base: Option<T>,
    pub user: Option<T>,
    pub revision: Option<String>,
    pub writable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFormStatus {
    Loading,
    Ready,
    Error,
}

impl<T> Default for ConfigFormSnapshot<T> {
    fn default() -> Self {
        Self {
            status: ConfigFormStatus::Loading,
            value: None,
            base: None,
            user: None,
            revision: None,
            writable: false,
        }
    }
}

/// Optional-field patch used in place of TypeScript's `Partial`.
#[derive(Clone, Debug, Default)]
pub struct ConfigFormPatch<T> {
    pub status: Option<ConfigFormStatus>,
    pub value: Option<Option<T>>,
    pub base: Option<Option<T>>,
    pub user: Option<Option<T>>,
    pub revision: Option<Option<String>>,
    pub writable: Option<bool>,
}

impl<T> Default for WriteLog<T> {
    fn default() -> Self {
        Self {
            set: Vec::new(),
            mutate: Vec::new(),
            unset: Vec::new(),
        }
    }
}

struct WriteLog<T> {
    set: Vec<T>,
    mutate: Vec<T>,
    unset: Vec<usize>,
}

struct FormState<T> {
    store: SnapshotStore<ConfigFormSnapshot<T>>,
    log: Mutex<WriteLog<T>>,
}

/// Scope face handed to the service under test.
pub struct ConfigForm<T> {
    state: Arc<FormState<T>>,
}

impl<T> Clone for ConfigForm<T> {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}

impl<T> ConfigForm<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    pub fn get_snapshot(&self) -> ConfigFormSnapshot<T> {
        self.state.store.get_snapshot()
    }

    pub fn subscribe(&self, listener: Listener) -> Subscription {
        self.state.store.subscribe(listener)
    }

    /// Record and resolve a `set` write. Host acceptance is published by the
    /// test through [`StubConfigForm::publish`], exactly as in the oracle.
    pub async fn set(&self, value: T) -> bool {
        self.state
            .log
            .lock()
            .expect("config form log poisoned")
            .set
            .push(value);
        true
    }

    /// Record and resolve a `mutate` write. The mutator evaluates against the
    /// current value so feature code observes realistic input even though the
    /// Host echo remains test-owned.
    pub async fn mutate(&self, mutate: impl FnOnce(Option<&T>) -> T) -> bool {
        let current = self.state.store.get_snapshot().value;
        let next = mutate(current.as_ref());
        self.state
            .log
            .lock()
            .expect("config form log poisoned")
            .mutate
            .push(next);
        true
    }

    /// Record and resolve an `unset` write.
    pub async fn unset(&self) -> bool {
        let mut log = self.state.log.lock().expect("config form log poisoned");
        let next = log.unset.len() + 1;
        log.unset.push(next);
        true
    }
}

/// Handle over one stubbed scope: the scope, write records, and publication controls.
pub struct StubConfigForm<T> {
    state: Arc<FormState<T>>,
}

impl<T> Clone for StubConfigForm<T> {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}

impl<T> StubConfigForm<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    /// The scope face handed to the service under test.
    pub fn scope(&self) -> ConfigForm<T> {
        ConfigForm {
            state: Arc::clone(&self.state),
        }
    }

    pub fn set_calls(&self) -> Vec<T> {
        self.state
            .log
            .lock()
            .expect("config form log poisoned")
            .set
            .clone()
    }

    pub fn mutate_calls(&self) -> Vec<T> {
        self.state
            .log
            .lock()
            .expect("config form log poisoned")
            .mutate
            .clone()
    }

    pub fn unset_call_count(&self) -> usize {
        self.state
            .log
            .lock()
            .expect("config form log poisoned")
            .unset
            .len()
    }

    /// How many listeners are currently subscribed.
    pub fn listener_count(&self) -> usize {
        self.state.store.listener_count()
    }

    /// Replace part of the snapshot and notify subscribers, as a Host
    /// acceptance would.
    pub fn publish(&self, next: ConfigFormPatch<T>) {
        self.state.store.update_always(|snapshot| {
            if let Some(status) = next.status {
                snapshot.status = status;
            }
            if let Some(value) = next.value {
                snapshot.value = value;
            }
            if let Some(base) = next.base {
                snapshot.base = base;
            }
            if let Some(user) = next.user {
                snapshot.user = user;
            }
            if let Some(revision) = next.revision {
                snapshot.revision = revision;
            }
            if let Some(writable) = next.writable {
                snapshot.writable = writable;
            }
        });
    }
}

/// Build an in-memory settings scope starting in the loading state.
pub fn stub_config_form<T>() -> StubConfigForm<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    StubConfigForm {
        state: Arc::new(FormState {
            store: SnapshotStore::new(ConfigFormSnapshot::default()),
            log: Mutex::new(WriteLog::default()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc as StdArc;

    #[tokio::test]
    async fn starts_loading_records_writes_and_publishes() {
        let stub = stub_config_form::<String>();
        let scope = stub.scope();
        assert_eq!(scope.get_snapshot().status, ConfigFormStatus::Loading);
        assert!(scope.set("one".into()).await);
        assert!(scope.unset().await);
        assert_eq!(stub.set_calls(), ["one"]);
        assert_eq!(stub.unset_call_count(), 1);
        let calls = StdArc::new(Mutex::new(0usize));
        let calls_clone = calls.clone();
        let subscription = scope.subscribe(StdArc::new(move || {
            *calls_clone.lock().unwrap() += 1;
        }));
        stub.publish(ConfigFormPatch {
            status: Some(ConfigFormStatus::Ready),
            value: Some(Some("accepted".into())),
            writable: Some(true),
            ..Default::default()
        });
        assert_eq!(scope.get_snapshot().value.as_deref(), Some("accepted"));
        assert_eq!(*calls.lock().unwrap(), 1);
        assert_eq!(stub.listener_count(), 1);
        drop(subscription);
        assert_eq!(stub.listener_count(), 0);
    }
}
