use dsh_prelude::async_trait;
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Connect,
    SignOut,
    Retry,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Starting,
    WaitingBrowser,
    Exchanging,
    Committing,
    Authorized,
    Cancelled,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorizationReason {
    Missing,
    Rejected,
    Scope,
    Expired,
    Binding,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Connected,
    Connecting,
    Reconnecting,
    WaitingAuthorization(AuthorizationReason),
    Closed,
    WaitingCredentials,
    Disabled,
    Failed { retryable: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub id: String,
    pub phase: Phase,
    pub authorization_url: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub status: Status,
    pub authorization: Option<Attempt>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    Cancelled,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationResult {
    pub id: String,
    pub kind: Kind,
    pub outcome: Outcome,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub account: Option<Server>,
    pub operation: Option<Attempt>,
    pub result: Option<OperationResult>,
}

#[derive(Debug)]
pub struct AccountError {
    pub code: &'static str,
    pub message: String,
}
impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for AccountError {}

#[async_trait]
pub trait Manager: Send + Sync {
    fn observe(&self, server: &str) -> watch::Receiver<Option<Server>>;
    async fn start_authorization(&self, server: &str) -> Result<Attempt, AccountError>;
    async fn cancel_authorization(
        &self,
        server: &str,
        attempt_id: &str,
    ) -> Result<(), AccountError>;
    async fn sign_out(&self, server: &str) -> Result<(), AccountError>;
    async fn restart(&self, server: &str) -> Result<(), AccountError>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copy {
    pub title: String,
    pub connect: String,
    pub activation: [String; 2],
    pub disconnected: String,
    pub waiting_browser: String,
    pub authorizing: String,
    pub connecting: String,
    pub connected: String,
    pub rejected: String,
    pub scope: String,
    pub sign_out: [String; 2],
    pub connected_notice: String,
    pub signed_out_notice: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(watch::Sender<Option<Server>>);
    #[async_trait]
    impl Manager for Fixture {
        fn observe(&self, _: &str) -> watch::Receiver<Option<Server>> {
            self.0.subscribe()
        }
        async fn start_authorization(&self, _: &str) -> Result<Attempt, AccountError> {
            let authorization = Attempt {
                id: "attempt".into(),
                phase: Phase::WaitingBrowser,
                authorization_url: Some("https://example.invalid".into()),
            };
            self.0.send_replace(Some(Server {
                status: Status::WaitingAuthorization(AuthorizationReason::Missing),
                authorization: Some(authorization.clone()),
            }));
            Ok(authorization)
        }
        async fn cancel_authorization(&self, _: &str, id: &str) -> Result<(), AccountError> {
            self.0.send_modify(|server| {
                if let Some(attempt) = server
                    .as_mut()
                    .and_then(|server| server.authorization.as_mut())
                    .filter(|attempt| attempt.id == id)
                {
                    attempt.phase = Phase::Cancelled;
                }
            });
            Ok(())
        }
        async fn sign_out(&self, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
        async fn restart(&self, _: &str) -> Result<(), AccountError> {
            Err(AccountError {
                code: "FIXTURE",
                message: "cannot restart".into(),
            })
        }
    }

    #[tokio::test]
    async fn projects_authorization_and_local_operation_results_until_removal() {
        let registry = Registry::new(Arc::new(Fixture(watch::channel(None).0)));
        assert!(registry.account("one").is_none());
        let registration = registry
            .register("one".into(), "bundle".into(), Copy::default())
            .ok()
            .unwrap();
        assert!(
            registry
                .register("two".into(), "bundle".into(), Copy::default())
                .is_err()
        );
        let account = registry.account("one").unwrap();
        assert_eq!(account.key(), "mcp:one");
        assert_eq!(
            present(&account.snapshot(), &account.copy).status,
            "status.checking"
        );
        let mut statuses = account.watch_status();
        let id = account.start(Kind::Connect).await.unwrap();
        assert!(statuses.has_changed().unwrap());
        statuses.borrow_and_update();
        assert_eq!(
            present(&account.snapshot(), &account.copy).actions,
            [Action::Open, Action::Cancel]
        );
        account.cancel("different").await.unwrap();
        assert_eq!(account.snapshot().operation.unwrap().id, id);
        account.cancel(&id).await.unwrap();
        assert_eq!(
            account.snapshot().result.unwrap().outcome,
            Outcome::Cancelled
        );
        assert_eq!(
            account.start(Kind::Retry).await.unwrap_err().code,
            "FIXTURE"
        );
        let signed_out = account.start(Kind::SignOut).await.unwrap();
        assert_eq!(account.snapshot().result.unwrap().id, signed_out);
        drop(registration);
        assert!(registry.account("one").is_none());
    }
}

pub struct Account {
    pub server: String,
    pub package: String,
    pub copy: Copy,
    manager: Arc<dyn Manager>,
    source: watch::Receiver<Option<Server>>,
    finished: watch::Sender<Option<OperationResult>>,
}

impl Account {
    pub fn key(&self) -> String {
        format!("mcp:{}", self.server)
    }

    pub fn snapshot(&self) -> Snapshot {
        let account = self.source.borrow().clone();
        let mut result = self.finished.borrow().clone();
        let mut operation = None;
        if let Some(attempt) = account
            .as_ref()
            .and_then(|account| account.authorization.as_ref())
        {
            let outcome = match attempt.phase {
                Phase::Authorized => Some(Outcome::Succeeded),
                Phase::Cancelled => Some(Outcome::Cancelled),
                Phase::Failed => Some(Outcome::Failed),
                _ => None,
            };
            if let Some(outcome) = outcome {
                result.get_or_insert_with(|| OperationResult {
                    id: attempt.id.clone(),
                    kind: Kind::Connect,
                    outcome,
                });
            } else {
                operation = Some(attempt.clone());
                result = None;
            }
        }
        Snapshot {
            account,
            operation,
            result,
        }
    }

    pub fn watch_status(&self) -> watch::Receiver<Option<Server>> {
        self.source.clone()
    }
    pub fn watch_finished(&self) -> watch::Receiver<Option<OperationResult>> {
        self.finished.subscribe()
    }

    pub async fn start(&self, kind: Kind) -> Result<String, AccountError> {
        match kind {
            Kind::Connect => {
                self.finished.send_replace(None);
                return Ok(self.manager.start_authorization(&self.server).await?.id);
            }
            Kind::SignOut => self.manager.sign_out(&self.server).await?,
            Kind::Retry => self.manager.restart(&self.server).await?,
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.finished.send_replace(Some(OperationResult {
            id: id.clone(),
            kind,
            outcome: Outcome::Succeeded,
        }));
        Ok(id)
    }

    pub async fn cancel(&self, attempt_id: &str) -> Result<(), AccountError> {
        self.manager
            .cancel_authorization(&self.server, attempt_id)
            .await
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Cancel,
    Connect,
    Reconnect,
    Reauthorize,
    SignOut,
    Retry,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Presentation<'a> {
    pub status: &'static str,
    pub badge: Option<&'static str>,
    pub detail: Option<&'a str>,
    pub actions: &'static [Action],
    pub failed: bool,
}

pub fn present<'a>(snapshot: &Snapshot, copy: &'a Copy) -> Presentation<'a> {
    let Some(server) = &snapshot.account else {
        return Presentation {
            status: "status.checking",
            badge: None,
            detail: None,
            actions: &[],
            failed: false,
        };
    };
    if let Some(attempt) = &snapshot.operation {
        let (status, detail, actions): (_, _, &[_]) = if attempt.phase == Phase::WaitingBrowser {
            (
                "status.waiting-browser",
                copy.waiting_browser.as_str(),
                &[Action::Open, Action::Cancel],
            )
        } else {
            (
                "status.authorizing",
                copy.authorizing.as_str(),
                &[Action::Cancel],
            )
        };
        return Presentation {
            status,
            badge: Some("badge.connecting"),
            detail: Some(detail),
            actions,
            failed: false,
        };
    }
    let authorization_failed = server
        .authorization
        .as_ref()
        .is_some_and(|attempt| attempt.phase == Phase::Failed);
    let (status, badge, detail, actions, failed): (_, _, &str, &[_], _) = match server.status {
        Status::Connected => (
            "status.connected",
            "badge.connected",
            &copy.connected,
            &[Action::Reauthorize, Action::SignOut],
            false,
        ),
        Status::Connecting | Status::Reconnecting => (
            "status.connecting",
            "badge.connecting",
            &copy.connecting,
            &[],
            false,
        ),
        Status::WaitingAuthorization(AuthorizationReason::Missing) => (
            "status.disconnected",
            "badge.disconnected",
            &copy.disconnected,
            &[Action::Connect],
            authorization_failed,
        ),
        Status::WaitingAuthorization(reason) => {
            let detail = match reason {
                AuthorizationReason::Rejected => copy.rejected.as_str(),
                AuthorizationReason::Scope => copy.scope.as_str(),
                AuthorizationReason::Expired => "detail.reconnect.expired",
                AuthorizationReason::Binding => "detail.reconnect.binding",
                AuthorizationReason::Missing => unreachable!(),
            };
            (
                "status.reconnect",
                "badge.reconnect",
                detail,
                &[Action::Reconnect],
                authorization_failed,
            )
        }
        status => {
            let actions: &[_] =
                if matches!(status, Status::Closed | Status::Failed { retryable: true }) {
                    &[Action::Retry]
                } else {
                    &[]
                };
            (
                "status.unavailable",
                "badge.unavailable",
                "detail.unavailable",
                actions,
                authorization_failed,
            )
        }
    };
    Presentation {
        status,
        badge: Some(badge),
        detail: Some(detail),
        actions,
        failed,
    }
}

type Entries = Mutex<BTreeMap<String, Arc<Account>>>;
pub struct Registration {
    entries: Weak<Entries>,
    server: String,
}
impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(entries) = self.entries.upgrade() {
            entries
                .lock()
                .expect("MCP account registry")
                .remove(&self.server);
        }
    }
}

pub struct Registry {
    entries: Arc<Entries>,
    manager: Arc<dyn Manager>,
}

impl Registry {
    pub fn new(manager: Arc<dyn Manager>) -> Self {
        Self {
            manager,
            entries: Arc::default(),
        }
    }

    pub fn register(
        &self,
        server: String,
        package: String,
        copy: Copy,
    ) -> Result<Registration, AccountError> {
        let source = self.manager.observe(&server);
        let mut entries = self.entries.lock().expect("MCP account registry");
        if entries.contains_key(&server)
            || entries.values().any(|account| account.package == package)
        {
            return Err(AccountError {
                code: "MCP_ACCOUNT_ALREADY_REGISTERED",
                message: format!("MCP account for {server} or {package} is already registered"),
            });
        }
        let account = Account {
            server: server.clone(),
            package,
            copy,
            manager: self.manager.clone(),
            source,
            finished: watch::channel(None).0,
        };
        entries.insert(server.clone(), Arc::new(account));
        Ok(Registration {
            entries: Arc::downgrade(&self.entries),
            server,
        })
    }

    pub fn account(&self, server: &str) -> Option<Arc<Account>> {
        self.entries
            .lock()
            .expect("MCP account registry")
            .get(server)
            .cloned()
    }
}
