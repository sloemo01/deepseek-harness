//! MCP connector account registration orchestration.

use std::sync::Arc;

use crate::units::u107b::account::{
    AccountError, ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountOperation,
    McpAccountKind, McpAccountView, McpManager, ServerAccount, present, section_copy,
};
use crate::units::u107b::types::McpAccountRegistration;

/// The presentation callback the connector account registry invokes for each snapshot.
pub type PresentAccount =
    Arc<dyn Fn(&McpAccountView) -> ConnectorAccountDisplay + Send + Sync + 'static>;

/// One MCP account prepared for the Host connector account registry.
pub struct ConnectorAccountRegistration {
    /// Stable key, `mcp:<server>` for accounts registered through [`McpAccounts`].
    pub key: String,
    /// npm package whose bundle page carries the section and tag.
    pub package_name: String,
    pub source: Arc<ServerAccount>,
    /// The operations a page button may start.
    pub operations: Vec<ConnectorAccountOperation>,
    pub copy: ConnectorAccountCopy,
    pub present: PresentAccount,
}

/// Idempotently withdraws a registered connector account.
pub type ConnectorAccountWithdrawal = Box<dyn FnMut() + Send + 'static>;

/// The Host connector account registry seam consumed by this package.
pub trait ConnectorAccounts: Send + Sync {
    /// Register one account until the returned disposer is invoked.
    fn register(
        &self,
        registration: ConnectorAccountRegistration,
    ) -> Result<ConnectorAccountWithdrawal, AccountError>;
}

/// Shows each connector's MCP server account in the connector account registry.
pub struct McpAccounts {
    manager: Arc<dyn McpManager>,
    connector_accounts: Arc<dyn ConnectorAccounts>,
}

impl McpAccounts {
    /// The Cordis service key used by the TypeScript service.
    pub const SERVICE_NAME: &'static str = "mcpAccounts";
    /// The Host dependencies injected by the TypeScript service.
    pub const INJECT: [&'static str; 2] = ["mcpManager", "connectorAccounts"];

    pub fn new(
        manager: Arc<dyn McpManager>,
        connector_accounts: Arc<dyn ConnectorAccounts>,
    ) -> Self {
        Self {
            manager,
            connector_accounts,
        }
    }

    /// Show one connector's server account on its bundle page until the returned disposer runs.
    pub fn register(
        &self,
        registration: McpAccountRegistration,
    ) -> Result<ConnectorAccountWithdrawal, AccountError> {
        let McpAccountRegistration {
            server,
            package_name,
            copy,
        } = registration;
        let source = Arc::new(ServerAccount::new(self.manager.clone(), server.clone()));
        let section = section_copy(&copy);
        let operations = vec![
            ConnectorAccountOperation {
                kind: McpAccountKind::Connect,
                notice: Some(copy.notice.connected.clone()),
            },
            ConnectorAccountOperation {
                kind: McpAccountKind::SignOut,
                notice: Some(copy.notice.signed_out.clone()),
            },
            ConnectorAccountOperation {
                kind: McpAccountKind::Retry,
                notice: None,
            },
        ];
        self.connector_accounts
            .register(ConnectorAccountRegistration {
                key: format!("mcp:{server}"),
                package_name,
                source,
                operations,
                copy: section,
                present: Arc::new(move |view| present(view, &copy)),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u107b::account::{
        ConnectorAccountCommand, ConnectorAccountPhase, McpAuthorizationReason,
        McpManagedServerStatus, McpManagedServerView, McpOAuthAttemptId, McpOAuthAttemptView,
        McpOAuthPhase, StatusListener, StatusUnsubscribe,
    };
    use crate::units::u107b::types::LocalizedText;
    use crate::units::u107b::types::{
        McpAccountActivationCopy, McpAccountCopy, McpAccountDetailCopy, McpAccountNoticeCopy,
        McpAccountSignOutCopy,
    };
    use dsh_prelude::async_trait;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn plain(value: &str) -> LocalizedText {
        LocalizedText::Plain(value.to_owned())
    }

    fn copy() -> McpAccountCopy {
        McpAccountCopy {
            title: plain("Acme account"),
            connect: plain("Connect Acme"),
            activation: McpAccountActivationCopy {
                title: plain("Connect Acme?"),
                body: plain("The connector is on."),
            },
            detail: McpAccountDetailCopy {
                disconnected: plain("Connect to use Acme."),
                waiting_browser: plain("Confirm in the Acme page."),
                authorizing: plain("Saving the Acme grant."),
                connecting: plain("Connecting to Acme."),
                connected: plain("Ask the agent to use Acme."),
                rejected: plain("Acme rejected the grant."),
                scope: plain("Acme needs a permission."),
            },
            sign_out: McpAccountSignOutCopy {
                title: plain("Sign out of Acme?"),
                body: plain("The saved grant is removed."),
            },
            notice: McpAccountNoticeCopy {
                connected: plain("Acme connected"),
                signed_out: plain("Signed out of Acme"),
            },
        }
    }

    struct FixtureManager {
        starts: AtomicUsize,
        sign_outs: AtomicUsize,
        restarts: AtomicUsize,
    }

    impl FixtureManager {
        fn starts(&self) -> usize {
            self.starts.load(Ordering::SeqCst)
        }
        fn sign_outs(&self) -> usize {
            self.sign_outs.load(Ordering::SeqCst)
        }
        fn restarts(&self) -> usize {
            self.restarts.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl McpManager for FixtureManager {
        fn list(&self) -> Vec<McpManagedServerView> {
            vec![McpManagedServerView {
                authorization: None,
                name: "acme".into(),
                configured: true,
                status: McpManagedServerStatus::WaitingAuthorization {
                    reason: McpAuthorizationReason::Missing,
                    last_error: "none".into(),
                },
            }]
        }

        fn observe_status(&self, _listener: StatusListener) -> StatusUnsubscribe {
            Box::new(|| {})
        }

        async fn start_authorization(
            &self,
            _server: &str,
        ) -> Result<McpOAuthAttemptView, AccountError> {
            self.starts.fetch_add(1, Ordering::SeqCst);
            Ok(McpOAuthAttemptView {
                id: McpOAuthAttemptId("attempt-1".into()),
                phase: McpOAuthPhase::Starting,
                authorization_url: None,
                last_error: None,
            })
        }

        async fn cancel_authorization(
            &self,
            _server: &str,
            _attempt: &McpOAuthAttemptId,
        ) -> Result<(), AccountError> {
            Ok(())
        }

        async fn sign_out(&self, _server: &str) -> Result<(), AccountError> {
            self.sign_outs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        async fn restart(&self, _server: &str) -> Result<(), AccountError> {
            self.restarts.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    struct Fixture {
        manager: Arc<FixtureManager>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                manager: Arc::new(FixtureManager {
                    starts: AtomicUsize::new(0),
                    sign_outs: AtomicUsize::new(0),
                    restarts: AtomicUsize::new(0),
                }),
            }
        }

        fn registration(&self) -> McpAccountRegistration {
            McpAccountRegistration {
                server: "acme".into(),
                package_name: "@acme/connector".into(),
                copy: copy(),
            }
        }
    }

    struct Capture {
        registration: Mutex<Option<ConnectorAccountRegistration>>,
    }

    impl ConnectorAccounts for Capture {
        fn register(
            &self,
            registration: ConnectorAccountRegistration,
        ) -> Result<ConnectorAccountWithdrawal, AccountError> {
            *self.registration.lock().expect("captured registration") = Some(registration);
            Ok(Box::new(|| {}))
        }
    }

    #[tokio::test]
    async fn registers_key_package_copy_operations_and_source() {
        let fixture = Fixture::new();
        let capture = Arc::new(Capture {
            registration: Mutex::new(None),
        });
        let service = McpAccounts::new(fixture.manager.clone(), capture.clone());
        let _withdraw = service.register(fixture.registration()).unwrap();
        let registered = capture
            .registration
            .lock()
            .expect("captured registration")
            .take()
            .unwrap();
        assert_eq!(registered.key, "mcp:acme");
        assert_eq!(registered.package_name, "@acme/connector");
        assert_eq!(registered.copy.title, plain("Acme account"));
        assert_eq!(registered.copy.activation.connect, plain("Connect Acme"));
        assert_eq!(registered.operations.len(), 3);
        assert_eq!(registered.operations[0].kind, McpAccountKind::Connect);
        assert_eq!(
            registered.operations[0].notice,
            Some(plain("Acme connected"))
        );
        assert_eq!(
            registered.operations[1].notice,
            Some(plain("Signed out of Acme"))
        );
        assert!(registered.operations[2].notice.is_none());

        let snapshot = registered.source.snapshot();
        let display = (registered.present)(&snapshot);
        assert_eq!(display.phase, ConnectorAccountPhase::Disconnected);
        assert_eq!(
            display.connect,
            Some(ConnectorAccountCommand::Start {
                operation: "connect".into()
            })
        );
        let id = registered
            .source
            .start(McpAccountKind::Connect)
            .await
            .unwrap();
        assert_eq!(id.0, "attempt-1");
        assert_eq!(fixture.manager.starts(), 1);
        registered
            .source
            .start(McpAccountKind::SignOut)
            .await
            .unwrap();
        registered
            .source
            .start(McpAccountKind::Retry)
            .await
            .unwrap();
        assert_eq!(fixture.manager.sign_outs(), 1);
        assert_eq!(fixture.manager.restarts(), 1);
    }

    #[test]
    fn propagates_registry_errors() {
        struct Reject;
        impl ConnectorAccounts for Reject {
            fn register(
                &self,
                registration: ConnectorAccountRegistration,
            ) -> Result<ConnectorAccountWithdrawal, AccountError> {
                Err(AccountError::new(
                    "CONNECTOR_ACCOUNT_ALREADY_REGISTERED",
                    format!(
                        "connectorAccounts: {} is already registered",
                        registration.key
                    ),
                ))
            }
        }
        let fixture = Fixture::new();
        let service = McpAccounts::new(fixture.manager.clone(), Arc::new(Reject));
        let error = match service.register(fixture.registration()) {
            Ok(_) => panic!("registry rejection must propagate"),
            Err(error) => error,
        };
        assert_eq!(
            error.message,
            "connectorAccounts: mcp:acme is already registered"
        );
    }

    #[allow(dead_code)]
    fn assert_fixture_types(_: McpManagedServerView, _: McpOAuthAttemptView) {
        let _ = McpManagedServerStatus::WaitingAuthorization {
            reason: McpAuthorizationReason::Missing,
            last_error: String::new(),
        };
    }
}
