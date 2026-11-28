//! Host-side registry of credential-free connector account projections.

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::marker::PhantomData;
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::futures::stream::{self, BoxStream, StreamExt};
use dsh_prelude::tokio::sync::watch;

use super::types::{
    ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountEntry,
    ConnectorAccountOperation, ConnectorAccountOperationRef, ConnectorAccountResultRef,
    ConnectorAccountView, ConnectorAccountsView, ConnectorOperationId, ConnectorOperationOutcome,
};

/// Structural view projection required by the registry. It is implemented by
/// [`ConnectorAccountView`] for every registrant-owned account payload.
pub trait AccountViewProjection {
    fn operation_projection(&self) -> Option<&super::types::ConnectorOperation>;
    fn result_projection(&self) -> Option<&super::types::ConnectorOperationResult>;
}

impl<Account> AccountViewProjection for ConnectorAccountView<Account> {
    fn operation_projection(&self) -> Option<&super::types::ConnectorOperation> {
        self.operation.as_ref()
    }

    fn result_projection(&self) -> Option<&super::types::ConnectorOperationResult> {
        self.result.as_ref()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorAccountError {
    message: String,
}

impl ConnectorAccountError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for ConnectorAccountError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for ConnectorAccountError {}

pub type ConnectorAccountResult<T> = Result<T, ConnectorAccountError>;
pub type SourceFuture<T> = BoxFuture<'static, ConnectorAccountResult<T>>;
pub type SourceDisposer = Box<dyn FnOnce() + Send>;

/// One account source, implemented by the connector that owns the account.
///
/// Methods mirror the TypeScript source contract. Rust uses futures for both synchronous and
/// asynchronous starts; a synchronous implementation returns `Box::pin(async move { Ok(id) })`.
pub trait ConnectorAccountSource<View>: Send + Sync {
    fn snapshot(&self) -> View;
    /// Listen for account changes. The returned disposer runs at most once when registration ends.
    fn observe(&self, listener: Box<dyn Fn() + Send + Sync>) -> SourceDisposer;
    /// Start a check unless an operation runs; a source whose view is current does nothing.
    fn refresh(&self);
    fn start(&self, kind: String) -> SourceFuture<ConnectorOperationId>;
    fn cancel(&self, id: ConnectorOperationId) -> SourceFuture<()>;
}

pub type Present<View> = Arc<dyn Fn(&View) -> ConnectorAccountDisplay + Send + Sync>;

/// One connector account registered with the Host registry.
pub struct ConnectorAccountRegistration<Source, View, P>
where
    Source: ConnectorAccountSource<View>,
    P: Fn(&View) -> ConnectorAccountDisplay + Send + Sync + 'static,
{
    pub key: String,
    pub package_name: Option<String>,
    pub source: Source,
    pub operations: Vec<ConnectorAccountOperation>,
    pub copy: ConnectorAccountCopy,
    pub present: P,
    view: PhantomData<fn() -> View>,
}

impl<Source, View, P> ConnectorAccountRegistration<Source, View, P>
where
    Source: ConnectorAccountSource<View>,
    P: Fn(&View) -> ConnectorAccountDisplay + Send + Sync + 'static,
{
    pub fn new(
        key: impl Into<String>,
        package_name: Option<String>,
        source: Source,
        operations: Vec<ConnectorAccountOperation>,
        copy: ConnectorAccountCopy,
        present: P,
    ) -> Self {
        Self {
            key: key.into(),
            package_name,
            source,
            operations,
            copy,
            present,
            view: PhantomData,
        }
    }
}

trait AccountBox: Send + Sync {
    fn package_name(&self) -> Option<&str>;
    fn entry(&self) -> ConnectorAccountEntry;
    fn refresh(&self);
    fn start(&self, operation: String) -> SourceFuture<ConnectorOperationId>;
    fn cancel(&self, id: ConnectorOperationId) -> SourceFuture<()>;
    fn observe(&self, listener: Box<dyn Fn() + Send + Sync>) -> SourceDisposer;
}

struct Registered<Source, View, P>
where
    Source: ConnectorAccountSource<View>,
    P: Fn(&View) -> ConnectorAccountDisplay + Send + Sync + 'static,
{
    key: String,
    package_name: Option<String>,
    source: Source,
    operations: Vec<ConnectorAccountOperation>,
    copy: ConnectorAccountCopy,
    present: P,
    view: PhantomData<fn() -> View>,
}

impl<Source, View, P> Registered<Source, View, P>
where
    Source: ConnectorAccountSource<View>,
    P: Fn(&View) -> ConnectorAccountDisplay + Send + Sync + 'static,
{
    fn operation_kind(&self, operation: &str) -> Option<&str> {
        self.operations
            .iter()
            .find(|candidate| candidate.kind == operation)
            .map(|candidate| candidate.kind.as_str())
    }
}

impl<Source, View, P> AccountBox for Registered<Source, View, P>
where
    Source: ConnectorAccountSource<View>,
    View: AccountViewProjection + Send + Sync + 'static,
    P: Fn(&View) -> ConnectorAccountDisplay + Send + Sync + 'static,
{
    fn package_name(&self) -> Option<&str> {
        self.package_name.as_deref()
    }

    fn entry(&self) -> ConnectorAccountEntry {
        let view = self.source.snapshot();
        let result_notice = view.result_projection().and_then(|result| {
            (result.outcome == ConnectorOperationOutcome::Succeeded)
                .then(|| {
                    self.operations
                        .iter()
                        .find(|candidate| candidate.kind == result.kind)
                        .and_then(|operation| operation.notice.clone())
                })
                .flatten()
        });
        ConnectorAccountEntry {
            key: self.key.clone(),
            package_name: self.package_name.clone(),
            copy: self.copy.clone(),
            display: (self.present)(&view),
            operation: view
                .operation_projection()
                .map(|operation| ConnectorAccountOperationRef {
                    id: operation.id.clone(),
                    authorization_url: operation.authorization_url.clone(),
                }),
            result: view
                .result_projection()
                .map(|result| ConnectorAccountResultRef {
                    id: result.id.clone(),
                    notice: result_notice,
                }),
        }
    }

    fn refresh(&self) {
        self.source.refresh();
    }

    fn start(&self, operation: String) -> SourceFuture<ConnectorOperationId> {
        let Some(kind) = self.operation_kind(&operation).map(str::to_owned) else {
            let message = format!(
                "connectorAccounts: {} has no page operation {operation}",
                self.key
            );
            return Box::pin(async move { Err(ConnectorAccountError::new(message)) });
        };
        self.source.start(kind)
    }

    fn cancel(&self, id: ConnectorOperationId) -> SourceFuture<()> {
        self.source.cancel(id)
    }

    fn observe(&self, listener: Box<dyn Fn() + Send + Sync>) -> SourceDisposer {
        self.source.observe(listener)
    }
}

struct AccountRecord {
    id: u64,
    account: Arc<dyn AccountBox>,
    stop: Option<SourceDisposer>,
}

#[derive(Default)]
struct RegistryState {
    accounts: Vec<(String, AccountRecord)>,
    sender: Option<watch::Sender<ConnectorAccountsView>>,
    subscribers: usize,
    next_registration: u64,
}

impl RegistryState {
    fn view(&self) -> ConnectorAccountsView {
        ConnectorAccountsView {
            accounts: self
                .accounts
                .iter()
                .map(|(_, record)| record.account.entry())
                .collect(),
        }
    }

    fn publish(&mut self) {
        let view = self.view();
        if let Some(sender) = &self.sender {
            sender.send_replace(view);
        }
    }
}

/// Holds registered accounts and serves their public projections to the Plugins page.
#[derive(Clone)]
pub struct ConnectorAccounts {
    inner: Arc<Mutex<RegistryState>>,
}

impl Default for ConnectorAccounts {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnectorAccounts {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RegistryState {
                accounts: Vec::new(),
                sender: Some(
                    watch::channel(ConnectorAccountsView {
                        accounts: Vec::new(),
                    })
                    .0,
                ),
                subscribers: 0,
                next_registration: 0,
            })),
        }
    }

    /// Register one account. The returned guard withdraws it on `dispose` or drop; withdrawal is idempotent.
    pub fn register<Source, View, P>(
        &self,
        registration: ConnectorAccountRegistration<Source, View, P>,
    ) -> ConnectorAccountResult<RegistrationDisposer>
    where
        Source: ConnectorAccountSource<View> + 'static,
        View: AccountViewProjection + Send + Sync + 'static,
        P: Fn(&View) -> ConnectorAccountDisplay + Send + Sync + 'static,
    {
        let key = registration.key.clone();
        let package_name = registration.package_name.clone();
        {
            let state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            if state.accounts.iter().any(|(existing, _)| existing == &key) {
                return Err(ConnectorAccountError::new(format!(
                    "connectorAccounts: {key} is already registered"
                )));
            }
            if package_name.as_ref().is_some_and(|package| {
                state
                    .accounts
                    .iter()
                    .any(|(_, record)| record.account.package_name() == Some(package.as_str()))
            }) {
                return Err(ConnectorAccountError::new(format!(
                    "connectorAccounts: {} already has an account",
                    package_name.expect("checked package name")
                )));
            }
        }

        let registered = Registered {
            key: key.clone(),
            package_name,
            source: registration.source,
            operations: registration.operations,
            copy: registration.copy,
            present: registration.present,
            view: PhantomData,
        };
        let account: Arc<dyn AccountBox> = Arc::new(registered);
        let registration_id = {
            let mut state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            state.next_registration += 1;
            let id = state.next_registration;
            state.accounts.push((
                key.clone(),
                AccountRecord {
                    id,
                    account: account.clone(),
                    stop: None,
                },
            ));
            id
        };

        // The account is visible before `observe`, as in the TypeScript registry. The callback is
        // installed without holding the registry lock so a synchronous source notification cannot deadlock.
        let weak = Arc::downgrade(&self.inner);
        let stop = account.observe(Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner
                    .lock()
                    .expect("connector accounts registry poisoned")
                    .publish();
            }
        }));
        {
            let mut state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            let (_, record) = state
                .accounts
                .iter_mut()
                .find(|(existing, record)| existing == &key && record.id == registration_id)
                .expect("new connector account registration is present");
            record.stop = Some(stop);
        }

        let refresh = {
            let state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            state.subscribers > 0
        };
        if refresh {
            account.refresh();
        }
        self.inner
            .lock()
            .expect("connector accounts registry poisoned")
            .publish();
        Ok(RegistrationDisposer {
            inner: Arc::downgrade(&self.inner),
            key,
            registration_id,
            active: true,
        })
    }

    /// Follow every registered account. Each receiver first gets the current projection; later
    /// changes are coalesced to the latest complete projection, matching the TypeScript async generator.
    pub fn watch(&self) -> BoxStream<'static, ConnectorAccountsView> {
        let (sender, guard) = {
            let mut state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            let Some(sender) = state.sender.clone() else {
                return stream::empty().boxed();
            };
            state.subscribers += 1;
            (sender, SubscriberGuard::new(Arc::downgrade(&self.inner)))
        };
        let mut receiver = sender.subscribe();
        // A new subscriber refreshes each account, exactly as the first read of the TypeScript stream does.
        let accounts = {
            let state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            state
                .accounts
                .iter()
                .map(|(_, record)| record.account.clone())
                .collect::<Vec<_>>()
        };
        for account in accounts {
            account.refresh();
        }
        let initial = receiver.borrow_and_update().clone();
        stream::unfold(
            (receiver, Some(initial), guard),
            |(mut receiver, initial, guard)| async move {
                if let Some(view) = initial {
                    return Some((view, (receiver, None, guard)));
                }
                match receiver.changed().await {
                    Ok(()) => {
                        let view = receiver.borrow_and_update().clone();
                        Some((view, (receiver, None, guard)))
                    }
                    Err(_) => None,
                }
            },
        )
        .boxed()
    }

    /// Start one of the operations the account registered as page actions.
    pub async fn start(
        &self,
        key: &str,
        operation: &str,
    ) -> ConnectorAccountResult<ConnectorOperationId> {
        let future = {
            let state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            let (_, record) = state
                .accounts
                .iter()
                .find(|(existing, _)| existing == key)
                .ok_or_else(|| {
                    ConnectorAccountError::new(format!(
                        "connectorAccounts: {key} is not registered"
                    ))
                })?;
            record.account.start(operation.to_owned())
        };
        future.await
    }

    /// Cancel one operation while its phase is cancellable, and wait for the source to settle it.
    pub async fn cancel(&self, key: &str, id: ConnectorOperationId) -> ConnectorAccountResult<()> {
        let future = {
            let state = self
                .inner
                .lock()
                .expect("connector accounts registry poisoned");
            let (_, record) = state
                .accounts
                .iter()
                .find(|(existing, _)| existing == key)
                .ok_or_else(|| {
                    ConnectorAccountError::new(format!(
                        "connectorAccounts: {key} is not registered"
                    ))
                })?;
            record.account.cancel(id)
        };
        future.await
    }

    /// End every active and future stream. Registered sources remain owned by their registrations,
    /// as in the TypeScript registry lifetime.
    pub fn dispose(&self) {
        self.inner
            .lock()
            .expect("connector accounts registry poisoned")
            .sender = None;
    }
}

fn state_publish(inner: &Arc<Mutex<RegistryState>>) {
    inner
        .lock()
        .expect("connector accounts registry poisoned")
        .publish();
}

/// Idempotent withdrawal of one registered account.
pub struct RegistrationDisposer {
    inner: Weak<Mutex<RegistryState>>,
    key: String,
    registration_id: u64,
    active: bool,
}

impl RegistrationDisposer {
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        let stop = {
            let mut state = inner.lock().expect("connector accounts registry poisoned");
            state
                .accounts
                .iter_mut()
                .find(|(key, record)| key == &self.key && record.id == self.registration_id)
                .and_then(|(_, record)| record.stop.take())
        };
        // Source observation stops before the account leaves the registry, preserving the exact
        // withdrawal order without invoking user code under the registry lock.
        if let Some(stop) = stop {
            stop();
        }
        let removed = {
            let mut state = inner.lock().expect("connector accounts registry poisoned");
            state
                .accounts
                .iter()
                .position(|(key, record)| key == &self.key && record.id == self.registration_id)
                .map(|index| state.accounts.remove(index))
                .is_some()
        };
        if removed {
            state_publish(&inner);
        }
    }
}

impl Drop for RegistrationDisposer {
    fn drop(&mut self) {
        self.dispose();
    }
}

struct SubscriberGuard {
    inner: Weak<Mutex<RegistryState>>,
}

impl SubscriberGuard {
    fn new(inner: Weak<Mutex<RegistryState>>) -> Self {
        Self { inner }
    }
}

impl Drop for SubscriberGuard {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            let mut state = inner.lock().expect("connector accounts registry poisoned");
            state.subscribers = state.subscribers.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use dsh_prelude::futures::StreamExt;
    use dsh_prelude::futures::executor::block_on;

    use super::*;
    use crate::units::u139c::types::{
        ConnectorAccountActivationCopy, ConnectorAccountOperation, ConnectorAccountPhase,
        ConnectorOperation, ConnectorOperationResult,
    };

    type View = ConnectorAccountView<String>;

    struct FakeSource {
        view: Mutex<View>,
        listeners: Arc<Mutex<BTreeMap<u64, Box<dyn Fn() + Send + Sync>>>>,
        next_listener: Mutex<u64>,
        refresh_count: Mutex<usize>,
        started: Mutex<Vec<String>>,
        cancelled: Mutex<Vec<ConnectorOperationId>>,
    }

    impl FakeSource {
        fn new(account: &str) -> Self {
            Self {
                view: Mutex::new(ConnectorAccountView {
                    account: account.into(),
                    operation: None,
                    result: None,
                }),
                listeners: Arc::new(Mutex::new(BTreeMap::new())),
                next_listener: Mutex::new(0),
                refresh_count: Mutex::new(0),
                started: Mutex::new(Vec::new()),
                cancelled: Mutex::new(Vec::new()),
            }
        }

        fn publish(&self, update: impl FnOnce(&mut View)) {
            update(&mut self.view.lock().unwrap());
            for listener in self.listeners.lock().unwrap().values() {
                listener();
            }
        }
    }

    impl ConnectorAccountSource<View> for FakeSource {
        fn snapshot(&self) -> View {
            self.view.lock().unwrap().clone()
        }

        fn observe(&self, listener: Box<dyn Fn() + Send + Sync>) -> SourceDisposer {
            let mut next = self.next_listener.lock().unwrap();
            *next += 1;
            let id = *next;
            self.listeners.lock().unwrap().insert(id, listener);
            let listeners = self.listeners.clone();
            Box::new(move || {
                listeners.lock().unwrap().remove(&id);
            })
        }

        fn refresh(&self) {
            *self.refresh_count.lock().unwrap() += 1;
        }

        fn start(&self, kind: String) -> SourceFuture<ConnectorOperationId> {
            self.started.lock().unwrap().push(kind);
            Box::pin(async { Ok("op-1".into()) })
        }

        fn cancel(&self, id: ConnectorOperationId) -> SourceFuture<()> {
            self.cancelled.lock().unwrap().push(id);
            Box::pin(async { Ok(()) })
        }
    }

    impl Clone for FakeSource {
        fn clone(&self) -> Self {
            panic!("FakeSource is not cloneable")
        }
    }

    // The test source is moved into registration and shared by the registry only through the trait object.
    // For direct inspection these counters are read through a parallel Arc mirror in `registration()`.
    struct Mirror {
        source: Arc<FakeSource>,
    }

    impl ConnectorAccountSource<View> for Mirror {
        fn snapshot(&self) -> View {
            self.source.snapshot()
        }
        fn observe(&self, listener: Box<dyn Fn() + Send + Sync>) -> SourceDisposer {
            self.source.observe(listener)
        }
        fn refresh(&self) {
            self.source.refresh()
        }
        fn start(&self, kind: String) -> SourceFuture<ConnectorOperationId> {
            self.source.start(kind)
        }
        fn cancel(&self, id: ConnectorOperationId) -> SourceFuture<()> {
            self.source.cancel(id)
        }
    }

    fn copy() -> ConnectorAccountCopy {
        ConnectorAccountCopy {
            title: "Fixture account".into(),
            hint: "Shared.".into(),
            activation: ConnectorAccountActivationCopy {
                title: "Connect".into(),
                body: "On.".into(),
                connect: "Connect".into(),
            },
        }
    }

    fn present(view: &View) -> ConnectorAccountDisplay {
        ConnectorAccountDisplay {
            phase: if view.account == "in" {
                ConnectorAccountPhase::Connected
            } else {
                ConnectorAccountPhase::Disconnected
            },
            status: view.account.clone().into(),
            badge: None,
            buttons: Vec::new(),
            connect: None,
            detail: None,
            notes: Vec::new(),
            failure: None,
        }
    }

    fn registration(
        key: &str,
        package_name: Option<String>,
        source: Arc<FakeSource>,
    ) -> ConnectorAccountRegistration<Mirror, View, fn(&View) -> ConnectorAccountDisplay> {
        ConnectorAccountRegistration::new(
            key,
            package_name,
            Mirror { source },
            vec![
                ConnectorAccountOperation {
                    kind: "check".into(),
                    notice: None,
                },
                ConnectorAccountOperation {
                    kind: "connect".into(),
                    notice: Some("Fixture connected".into()),
                },
            ],
            copy(),
            present,
        )
    }

    #[test]
    fn publishes_current_projection_then_coalesced_updates_and_withdrawal() {
        block_on(async {
            let registry = ConnectorAccounts::new();
            let source = Arc::new(FakeSource::new("out"));
            let mut withdraw = registry
                .register(registration(
                    "@acme/fixture",
                    Some("@acme/fixture".into()),
                    source.clone(),
                ))
                .unwrap();
            assert_eq!(*source.refresh_count.lock().unwrap(), 0);

            let mut stream = registry.watch();
            assert_eq!(*source.refresh_count.lock().unwrap(), 1);
            let first = stream.next().await.unwrap();
            assert_eq!(first.accounts.len(), 1);
            assert_eq!(first.accounts[0].key, "@acme/fixture");
            assert_eq!(
                first.accounts[0].package_name.as_deref(),
                Some("@acme/fixture")
            );
            assert_eq!(
                first.accounts[0].display.phase,
                ConnectorAccountPhase::Disconnected
            );

            source.publish(|view| {
                view.operation = Some(ConnectorOperation {
                    id: "op-1".into(),
                    kind: "connect".into(),
                    phase: "authorizing".into(),
                    cancellable: true,
                    authorization_url: Some("https://example.com/a".into()),
                });
            });
            let waiting = stream.next().await.unwrap();
            assert_eq!(
                waiting.accounts[0].operation,
                Some(ConnectorAccountOperationRef {
                    id: "op-1".into(),
                    authorization_url: Some("https://example.com/a".into()),
                })
            );

            source.publish(|view| {
                view.account = "in".into();
                view.operation = None;
                view.result = Some(ConnectorOperationResult {
                    id: "op-1".into(),
                    kind: "connect".into(),
                    outcome: ConnectorOperationOutcome::Succeeded,
                    failure: None,
                });
            });
            let connected = stream.next().await.unwrap();
            assert_eq!(
                connected.accounts[0].display.phase,
                ConnectorAccountPhase::Connected
            );
            assert_eq!(
                connected.accounts[0].result,
                Some(ConnectorAccountResultRef {
                    id: "op-1".into(),
                    notice: Some("Fixture connected".into()),
                })
            );

            withdraw.dispose();
            let empty = stream.next().await.unwrap();
            assert!(empty.accounts.is_empty());
            withdraw.dispose();
            assert!(source.listeners.lock().unwrap().is_empty());
        });
    }

    #[test]
    fn refuses_duplicate_key_or_package_and_validates_page_operations() {
        block_on(async {
            let registry = ConnectorAccounts::new();
            let source = Arc::new(FakeSource::new("out"));
            let _withdraw = registry
                .register(registration(
                    "@acme/fixture",
                    Some("@acme/fixture".into()),
                    source.clone(),
                ))
                .unwrap();
            assert_eq!(
                registry
                    .register(registration(
                        "@acme/fixture",
                        Some("@acme/fixture".into()),
                        Arc::new(FakeSource::new("out")),
                    ))
                    .map(|_| ())
                    .unwrap_err()
                    .message(),
                "connectorAccounts: @acme/fixture is already registered"
            );
            assert_eq!(
                registry
                    .register(registration(
                        "mcp:fixture",
                        Some("@acme/fixture".into()),
                        Arc::new(FakeSource::new("out")),
                    ))
                    .map(|_| ())
                    .unwrap_err()
                    .message(),
                "connectorAccounts: @acme/fixture already has an account"
            );
            assert_eq!(
                registry.start("@acme/fixture", "connect").await.unwrap(),
                "op-1".into()
            );
            assert_eq!(source.started.lock().unwrap().as_slice(), ["connect"]);
            assert_eq!(
                registry
                    .start("@acme/fixture", "sign-out")
                    .await
                    .map(|_| ())
                    .unwrap_err()
                    .message(),
                "connectorAccounts: @acme/fixture has no page operation sign-out"
            );
            assert_eq!(
                registry
                    .start("@acme/other", "connect")
                    .await
                    .map(|_| ())
                    .unwrap_err()
                    .message(),
                "connectorAccounts: @acme/other is not registered"
            );
            registry
                .cancel("@acme/fixture", "op-1".into())
                .await
                .unwrap();
            assert_eq!(source.cancelled.lock().unwrap().as_slice(), ["op-1".into()]);
        });
    }

    #[test]
    fn new_subscriber_refreshes_accounts_and_registry_dispose_ends_streams() {
        block_on(async {
            let registry = ConnectorAccounts::new();
            let idle = Arc::new(FakeSource::new("out"));
            let _idle_withdraw = registry
                .register(registration(
                    "@acme/idle",
                    Some("@acme/idle".into()),
                    idle.clone(),
                ))
                .unwrap();
            assert_eq!(*idle.refresh_count.lock().unwrap(), 0);
            let mut stream = registry.watch();
            assert_eq!(*idle.refresh_count.lock().unwrap(), 1);
            assert_eq!(stream.next().await.unwrap().accounts.len(), 1);

            let late = Arc::new(FakeSource::new("out"));
            let _late_withdraw = registry
                .register(registration(
                    "@acme/late",
                    Some("@acme/late".into()),
                    late.clone(),
                ))
                .unwrap();
            assert_eq!(*late.refresh_count.lock().unwrap(), 1);
            let update = stream.next().await.unwrap();
            assert_eq!(
                update
                    .accounts
                    .iter()
                    .map(|entry| entry.key.as_str())
                    .collect::<Vec<_>>(),
                ["@acme/idle", "@acme/late"]
            );

            registry.dispose();
            assert!(stream.next().await.is_none());
            assert!(registry.watch().next().await.is_none());
        });
    }
}
