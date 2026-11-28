//! Credential-free WeCom account state and operation views.
//!
//! These types intentionally use the JSON field names of the TypeScript
//! connector-account contract: the Plugins page and Host/client stream consume
//! camel-case values such as `botId` and `authorizationUrl`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Text in every language shipped by the plugin. The English entry is the
/// fallback required by the connector-account contract.
pub type LocalizedText = BTreeMap<String, String>;

/// Where one upstream skill download stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpstreamSkillsState {
    Installed,
    Downloading,
    Failed,
}

/// The CLI's authorization as the latest `auth show` reported it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WecomAuthorizationState {
    Unchecked,
    Unauthorized,
    Authorized,
}

/// The CLI's authorization and the state of the upstream guides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomAccountState {
    pub state: WecomAuthorizationState,
    /// The bound bot's id, when the CLI reports one with an authorized state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    /// Whether the guides the `wecom` skill indexes are in place, downloading,
    /// or unavailable until a check retries them.
    pub skills: UpstreamSkillsState,
}

impl WecomAccountState {
    pub const fn unchecked(skills: UpstreamSkillsState) -> Self {
        Self {
            state: WecomAuthorizationState::Unchecked,
            bot_id: None,
            skills,
        }
    }
}

/// The operations the Plugins page starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WecomOperationKind {
    Check,
    Connect,
}

impl WecomOperationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Connect => "connect",
        }
    }
}

/// The plugin-specific WeCom step of an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WecomPhase {
    Authorizing,
}

/// The complete phase union visible in a CLI-account operation view. The
/// `checking` and `cancelling` phases are owned by the account service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WecomOperationPhase {
    Authorizing,
    Checking,
    Cancelling,
}

/// The wecom-cli commands an operation runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WecomCommand {
    AuthInit,
    AuthStatus,
}

impl WecomCommand {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthInit => "auth-init",
            Self::AuthStatus => "auth-status",
        }
    }
}

/// The account operation in progress.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomOperation {
    pub id: String,
    pub kind: WecomOperationKind,
    pub phase: WecomOperationPhase,
    /// Whether the source cancels the operation in its current phase.
    pub cancellable: bool,
    /// The trusted authorization page offered while the operation waits for a scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

/// The last command a failed operation ran and its observed exit code. A
/// missing exit code means lookup/spawn failure, deadline expiry, termination
/// by signal, output overflow, or observer failure before a code existed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomCommandFailure {
    pub command: WecomCommand,
    pub exit_code: Option<i32>,
}

/// The result of the most recent finished operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WecomOperationOutcome {
    Succeeded,
    Cancelled,
    Failed,
}

/// The most recent finished operation, kept until another one starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomOperationResult {
    pub id: String,
    pub kind: WecomOperationKind,
    pub outcome: WecomOperationOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<WecomCommandFailure>,
}

/// The complete credential-free WeCom view the presenter reads after each change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WecomState {
    pub account: WecomAccountState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<WecomOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<WecomOperationResult>,
}

impl WecomState {
    pub const fn new(account: WecomAccountState) -> Self {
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
    use serde_json::json;

    #[test]
    fn wire_names_match_the_connector_account_contract() {
        let state = WecomState {
            account: WecomAccountState {
                state: WecomAuthorizationState::Authorized,
                bot_id: Some("bot-1".into()),
                skills: UpstreamSkillsState::Installed,
            },
            operation: Some(WecomOperation {
                id: "op".into(),
                kind: WecomOperationKind::Connect,
                phase: WecomOperationPhase::Authorizing,
                cancellable: true,
                authorization_url: Some("https://work.weixin.qq.com/qr".into()),
            }),
            result: Some(WecomOperationResult {
                id: "previous".into(),
                kind: WecomOperationKind::Check,
                outcome: WecomOperationOutcome::Failed,
                failure: Some(WecomCommandFailure {
                    command: WecomCommand::AuthStatus,
                    exit_code: None,
                }),
            }),
        };
        assert_eq!(
            serde_json::to_value(state).expect("serialize"),
            json!({
                "account": {"state":"authorized","botId":"bot-1","skills":"installed"},
                "operation": {"id":"op","kind":"connect","phase":"authorizing","cancellable":true,"authorizationUrl":"https://work.weixin.qq.com/qr"},
                "result": {"id":"previous","kind":"check","outcome":"failed","failure":{"command":"auth-status","exitCode":null}}
            })
        );
    }
}
