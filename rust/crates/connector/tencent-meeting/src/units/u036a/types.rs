//! Credential-free Tencent Meeting account and operation view types.

use serde::{Deserialize, Serialize};

/// Where an entry skill's upstream files stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpstreamSkillsState {
    Installed,
    Downloading,
    Failed,
}

impl UpstreamSkillsState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::Downloading => "downloading",
            Self::Failed => "failed",
        }
    }
}

/// The default tmeet account as the latest `auth status` observed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum TencentMeetingSignIn {
    Unchecked,
    SignedOut,
    Unverified,
    Connected {
        #[serde(rename = "userName")]
        user_name: String,
    },
}

impl TencentMeetingSignIn {
    pub fn state_name(&self) -> &'static str {
        match self {
            Self::Unchecked => "unchecked",
            Self::SignedOut => "signed-out",
            Self::Unverified => "unverified",
            Self::Connected { .. } => "connected",
        }
    }

    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    pub fn user_name(&self) -> Option<&str> {
        match self {
            Self::Connected { user_name } => Some(user_name),
            _ => None,
        }
    }
}

/// The default tmeet account and where the upstream guide stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TencentMeetingAccountState {
    #[serde(flatten)]
    pub sign_in: TencentMeetingSignIn,
    pub skills: UpstreamSkillsState,
}

impl TencentMeetingAccountState {
    pub fn new(sign_in: TencentMeetingSignIn, skills: UpstreamSkillsState) -> Self {
        Self { sign_in, skills }
    }

    pub fn unchecked(skills: UpstreamSkillsState) -> Self {
        Self::new(TencentMeetingSignIn::Unchecked, skills)
    }

    pub fn is_connected(&self) -> bool {
        self.sign_in.is_connected()
    }

    pub fn user_name(&self) -> Option<&str> {
        self.sign_in.user_name()
    }
}

/// The account operations the Plugins page starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TencentMeetingOperationKind {
    Check,
    SignIn,
    SignOut,
}

impl TencentMeetingOperationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::SignIn => "sign-in",
            Self::SignOut => "sign-out",
        }
    }
}

/// Tencent Meeting steps of an operation, besides the service's `checking` and `cancelling`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TencentMeetingPhase {
    Authorizing,
    SigningOut,
}

/// Every phase the complete account view can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TencentMeetingOperationPhase {
    Authorizing,
    SigningOut,
    Checking,
    Cancelling,
}

/// A phase the plugin may enter through its operation control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TencentMeetingStage {
    Authorizing,
    SigningOut,
    Checking,
}

/// The tmeet commands an operation runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TencentMeetingCommand {
    AuthStatus,
    AuthLogin,
    AuthLogout,
}

impl TencentMeetingCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuthStatus => "auth-status",
            Self::AuthLogin => "auth-login",
            Self::AuthLogout => "auth-logout",
        }
    }
}

/// The last command a failed operation ran and its exit code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TencentMeetingCommandFailure {
    pub command: TencentMeetingCommand,
    #[serde(rename = "exitCode")]
    pub exit_code: Option<i32>,
}

/// Identifies one Host-owned account operation across the browsers that show the account.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ConnectorOperationId(pub String);

impl From<&str> for ConnectorOperationId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for ConnectorOperationId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

/// The account operation in progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TencentMeetingOperation {
    pub id: ConnectorOperationId,
    pub kind: TencentMeetingOperationKind,
    pub phase: TencentMeetingOperationPhase,
    pub cancellable: bool,
    #[serde(rename = "authorizationUrl", skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

/// The outcome of a finished account operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectorOperationOutcome {
    Succeeded,
    Cancelled,
    Failed,
}

/// The most recent finished operation, kept until another one starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TencentMeetingOperationResult {
    pub id: ConnectorOperationId,
    pub kind: TencentMeetingOperationKind,
    pub outcome: ConnectorOperationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<TencentMeetingCommandFailure>,
}

/// The complete Tencent Meeting view the presenter reads after each change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TencentMeetingState {
    pub account: TencentMeetingAccountState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<TencentMeetingOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<TencentMeetingOperationResult>,
}

impl TencentMeetingState {
    pub fn account_only(account: TencentMeetingAccountState) -> Self {
        Self {
            account,
            operation: None,
            result: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_state_serializes_like_the_typescript_view() {
        let account = TencentMeetingAccountState::new(
            TencentMeetingSignIn::Connected {
                user_name: "测试 用户".into(),
            },
            UpstreamSkillsState::Installed,
        );
        let value = serde_json::to_value(&account).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "state": "connected",
                "userName": "测试 用户",
                "skills": "installed"
            })
        );
        assert_eq!(
            serde_json::from_value::<TencentMeetingAccountState>(value).unwrap(),
            account
        );
    }
}
