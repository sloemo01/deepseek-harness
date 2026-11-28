//! Credential-free DingTalk account and operation view types.
//!
//! The field names and discriminants intentionally match the TypeScript wire/view
//! contract; serde uses camelCase because the Plugins page and tests compare JSON
//! objects in that form.

use serde::{Deserialize, Serialize};

/// The current dws account as the latest check observed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum DingtalkAccountState {
    #[serde(rename = "unchecked")]
    Unchecked,
    #[serde(rename = "not-installed")]
    NotInstalled,
    #[serde(rename = "signed-out")]
    SignedOut,
    #[serde(rename = "unverified")]
    Unverified,
    #[serde(rename = "connected")]
    Connected {
        #[serde(rename = "userName", skip_serializing_if = "Option::is_none")]
        user_name: Option<String>,
        #[serde(rename = "corpName", skip_serializing_if = "Option::is_none")]
        corp_name: Option<String>,
    },
}

impl Default for DingtalkAccountState {
    fn default() -> Self {
        Self::Unchecked
    }
}

/// The account operations the Plugins page starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DingtalkOperationKind {
    #[serde(rename = "check")]
    Check,
    #[serde(rename = "sign-in")]
    SignIn,
    #[serde(rename = "sign-out")]
    SignOut,
}

/// DingTalk steps of an operation, besides the service's `checking` and `cancelling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DingtalkPhase {
    #[serde(rename = "downloading")]
    Downloading,
    #[serde(rename = "authorizing")]
    Authorizing,
    #[serde(rename = "signing-out")]
    SigningOut,
}

/// Phases plus the shared CLI-account phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DingtalkOperationPhase {
    #[serde(rename = "downloading")]
    Downloading,
    #[serde(rename = "authorizing")]
    Authorizing,
    #[serde(rename = "signing-out")]
    SigningOut,
    #[serde(rename = "checking")]
    Checking,
    #[serde(rename = "cancelling")]
    Cancelling,
}

/// The dws commands an operation runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DingtalkCommand {
    #[serde(rename = "auth-status")]
    AuthStatus,
    #[serde(rename = "auth-login")]
    AuthLogin,
    #[serde(rename = "auth-logout")]
    AuthLogout,
}

impl DingtalkCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthStatus => "auth-status",
            Self::AuthLogin => "auth-login",
            Self::AuthLogout => "auth-logout",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DingtalkOperation {
    pub id: String,
    pub kind: DingtalkOperationKind,
    pub phase: DingtalkOperationPhase,
    pub cancellable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DingtalkOperationOutcome {
    #[serde(rename = "succeeded")]
    Succeeded,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "cancelled")]
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DingtalkCommandFailure {
    pub command: DingtalkCommand,
    pub exit_code: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DingtalkOperationResult {
    pub id: String,
    pub kind: DingtalkOperationKind,
    pub outcome: DingtalkOperationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<DingtalkCommandFailure>,
}

/// The complete DingTalk view the presenter reads after each change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DingtalkState {
    pub account: DingtalkAccountState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<DingtalkOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<DingtalkOperationResult>,
}

impl DingtalkState {
    pub fn unchecked() -> Self {
        Self {
            account: DingtalkAccountState::Unchecked,
            operation: None,
            result: None,
        }
    }
}

/// Parsed `dws auth status --format json` output. Extra fields, including the
/// human-readable `success` and `message` members dws prints, are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DwsStatus {
    pub authenticated: bool,
    pub reason: Option<String>,
    pub user_name: Option<String>,
    pub corp_name: Option<String>,
    pub corp_id: Option<String>,
    pub user_id: Option<String>,
}
