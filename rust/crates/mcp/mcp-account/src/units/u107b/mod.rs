//! Rust port of `packages/mcp/mcp-account` unit `u107b`.
//!
//! The unit projects one MCP server's manager-owned status and OAuth attempt
//! into the connector-account display model, owns the shared localization
//! dictionaries, and prepares registrations for the Host connector-account
//! registry. It does not acquire, store, or read OAuth secrets.

mod account;
mod locales;
mod service;
mod types;

pub use account::{
    AccountError, AccountObservation, ConnectorAccountButton, ConnectorAccountButtonVariant,
    ConnectorAccountCommand, ConnectorAccountConfirmation, ConnectorAccountCopy,
    ConnectorAccountDisplay, ConnectorAccountFailure, ConnectorAccountNote,
    ConnectorAccountOperation, ConnectorAccountPhase, ConnectorOperation, ConnectorOperationId,
    ConnectorOperationOutcome, ConnectorOperationResult, McpAccountKind, McpAccountView,
    McpAuthorizationReason, McpCloseResult, McpConnectionFailureReason, McpManagedServerStatus,
    McpManagedServerView, McpManager, McpOAuthAttemptId, McpOAuthAttemptView, McpOAuthPhase,
    RunningPhase, ServerAccount, StatusListener, StatusUnsubscribe, is_running, operation_id,
    present, section_copy,
};
pub use locales::{McpAccountKey, text};
pub use service::{
    ConnectorAccountRegistration, ConnectorAccountWithdrawal, ConnectorAccounts, McpAccounts,
    PresentAccount,
};
pub use types::{
    LocalizedText, McpAccountActivationCopy, McpAccountCopy, McpAccountDetailCopy,
    McpAccountNoticeCopy, McpAccountRegistration, McpAccountSignOutCopy,
};
