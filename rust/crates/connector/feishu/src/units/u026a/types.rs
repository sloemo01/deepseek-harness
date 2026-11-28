//! Credential-free Feishu account and operation views.
//!
//! Serde representations intentionally use the TypeScript wire/property names:
//! `state`, `appId`, `userName`, `authorizationUrl`, and `exitCode`.

use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};

/// The Feishu app the CLI's default configuration uses, as `auth status` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FeishuAppId(String);

impl FeishuAppId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for FeishuAppId {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The CLI's default account as the latest check observed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum FeishuAccountState {
    Unchecked,
    Unconfigured,
    SignedOut {
        #[serde(rename = "appId")]
        app_id: FeishuAppId,
    },
    Unverified {
        #[serde(rename = "appId")]
        app_id: FeishuAppId,
    },
    Connected {
        #[serde(rename = "appId")]
        app_id: FeishuAppId,
        #[serde(rename = "userName", skip_serializing_if = "Option::is_none")]
        user_name: Option<String>,
    },
}

/// The account operations the Plugins page starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeishuOperationKind {
    Check,
    #[serde(rename = "link-app")]
    LinkApp,
    #[serde(rename = "sign-in")]
    SignIn,
    #[serde(rename = "sign-out")]
    SignOut,
}

impl FeishuOperationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::LinkApp => "link-app",
            Self::SignIn => "sign-in",
            Self::SignOut => "sign-out",
        }
    }
}

/// Feishu-owned steps of an operation, besides the service's `checking` and
/// `cancelling` phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeishuPhase {
    Configuring,
    Authorizing,
    Verifying,
    #[serde(rename = "signing-out")]
    SigningOut,
}

/// Phases the plugin may pass to `CliOperationControl.stage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeishuStage {
    Configuring,
    Authorizing,
    Verifying,
    #[serde(rename = "signing-out")]
    SigningOut,
    Checking,
}

/// Every phase that can appear in the credential-free account view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeishuOperationPhase {
    Configuring,
    Authorizing,
    Verifying,
    #[serde(rename = "signing-out")]
    SigningOut,
    Checking,
    Cancelling,
}

/// The lark-cli commands an operation runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FeishuCommand {
    #[serde(rename = "config-init")]
    ConfigInit,
    #[serde(rename = "auth-status")]
    AuthStatus,
    #[serde(rename = "auth-login")]
    AuthLogin,
    #[serde(rename = "auth-logout")]
    AuthLogout,
}

impl FeishuCommand {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ConfigInit => "config-init",
            Self::AuthStatus => "auth-status",
            Self::AuthLogin => "auth-login",
            Self::AuthLogout => "auth-logout",
        }
    }
}

/// The last command a failed operation ran and its exit code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuCommandFailure {
    pub command: FeishuCommand,
    #[serde(rename = "exitCode")]
    pub exit_code: Option<i32>,
}

/// The account operation in progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuOperation {
    pub id: String,
    pub kind: FeishuOperationKind,
    pub phase: FeishuOperationPhase,
    pub cancellable: bool,
    #[serde(rename = "authorizationUrl", skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

/// Settled operation outcomes exactly as the connector account registry models them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FeishuOutcome {
    Succeeded,
    Cancelled,
    Failed,
}

/// The most recent finished operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuOperationResult {
    pub id: String,
    pub kind: FeishuOperationKind,
    pub outcome: FeishuOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<FeishuCommandFailure>,
}

/// The complete credential-free view the presenter reads after each change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuState {
    pub account: FeishuAccountState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<FeishuOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<FeishuOperationResult>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_state_uses_the_typescript_wire_shape() {
        let connected = FeishuAccountState::Connected {
            app_id: FeishuAppId::new("cli_a"),
            user_name: None,
        };
        assert_eq!(
            serde_json::to_value(&connected).unwrap(),
            serde_json::json!({"state":"connected","appId":"cli_a"})
        );
        let decoded: FeishuAccountState =
            serde_json::from_value(serde_json::json!({"state":"signed-out","appId":"cli_a"}))
                .unwrap();
        assert_eq!(
            decoded,
            FeishuAccountState::SignedOut {
                app_id: FeishuAppId::new("cli_a")
            }
        );
    }

    #[test]
    fn operation_kind_uses_exact_kebab_case_names() {
        assert_eq!(
            serde_json::to_value(FeishuOperationKind::LinkApp).unwrap(),
            "link-app"
        );
        assert_eq!(FeishuCommand::AuthStatus.as_str(), "auth-status");
    }
}
