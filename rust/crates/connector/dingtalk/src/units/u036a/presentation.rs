//! Platform-neutral DingTalk account-section presenter.
//!
//! This is the render-model half of the TypeScript presentation module. It is
//! deliberately free of GPUI types so native, browser, and test presenters can
//! consume the same exact state machine and localized copy.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::units::u036a::locales::localized;
use crate::units::u036a::types::{
    DingtalkAccountState, DingtalkOperation, DingtalkOperationKind, DingtalkOperationOutcome,
    DingtalkOperationPhase, DingtalkState,
};

/// The npm package whose bundle page carries the account section.
pub const DINGTALK_PACKAGE: &str = "@deepseek-ai/dsh-dingtalk";

pub type LocalizedText = BTreeMap<String, String>;

fn text(key: &str) -> LocalizedText {
    localized(key, &BTreeMap::new())
}

fn text_with(key: &str, params: &[(&str, &str)]) -> LocalizedText {
    localized(key, &params.iter().copied().collect())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorAccountOperation {
    pub kind: DingtalkOperationKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorAccountActivation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub connect: LocalizedText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    pub hint: LocalizedText,
    pub activation: ConnectorAccountActivation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConnectorAccountCommand {
    #[serde(rename = "start")]
    Start { operation: DingtalkOperationKind },
    #[serde(rename = "cancel")]
    Cancel,
    #[serde(rename = "open")]
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectorAccountButtonVariant {
    #[serde(rename = "primary")]
    Primary,
    #[serde(rename = "ghost")]
    Ghost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorAccountConfirmation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub label: LocalizedText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorAccountButton {
    pub label: LocalizedText,
    pub command: ConnectorAccountCommand,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<ConnectorAccountButtonVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConnectorAccountConfirmation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorAccountFailure {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnectorAccountPhase {
    #[serde(rename = "checking")]
    Checking,
    #[serde(rename = "connecting")]
    Connecting,
    #[serde(rename = "disconnected")]
    Disconnected,
    #[serde(rename = "connected")]
    Connected,
    #[serde(rename = "unavailable")]
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorAccountDisplay {
    pub phase: ConnectorAccountPhase,
    pub status: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<LocalizedText>,
    pub buttons: Vec<ConnectorAccountButton>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect: Option<ConnectorAccountCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<LocalizedText>,
    pub notes: Vec<LocalizedText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<ConnectorAccountFailure>,
}

impl ConnectorAccountDisplay {
    fn new(phase: ConnectorAccountPhase, status: LocalizedText) -> Self {
        Self {
            phase,
            status,
            badge: None,
            buttons: vec![],
            connect: None,
            detail: None,
            notes: vec![],
            failure: None,
        }
    }
}

/// List the operations the section's buttons start; signing in and out report
/// a notice in the browser that started them.
pub fn operations() -> Vec<ConnectorAccountOperation> {
    vec![
        ConnectorAccountOperation {
            kind: DingtalkOperationKind::Check,
            notice: None,
        },
        ConnectorAccountOperation {
            kind: DingtalkOperationKind::SignIn,
            notice: Some(text("notice.connected")),
        },
        ConnectorAccountOperation {
            kind: DingtalkOperationKind::SignOut,
            notice: Some(text("notice.signed-out")),
        },
    ]
}

/// Write the section's title and hint, and the prompt after the bundle is
/// switched on while signed out.
pub fn copy() -> ConnectorAccountCopy {
    ConnectorAccountCopy {
        title: text("section.title"),
        hint: text("hint"),
        activation: ConnectorAccountActivation {
            title: text("activation.title"),
            body: text("activation.body"),
            connect: text("action.connect"),
        },
    }
}

fn start(operation: DingtalkOperationKind) -> ConnectorAccountCommand {
    ConnectorAccountCommand::Start { operation }
}

fn cancel_button() -> ConnectorAccountButton {
    ConnectorAccountButton {
        label: text("action.cancel"),
        command: ConnectorAccountCommand::Cancel,
        variant: Some(ConnectorAccountButtonVariant::Ghost),
        confirm: None,
    }
}

fn step(operation: &DingtalkOperation) -> &'static str {
    if operation.kind == DingtalkOperationKind::SignOut {
        "step.signing-out"
    } else if operation.phase == DingtalkOperationPhase::Authorizing {
        "step.authorizing"
    } else {
        "step.connecting"
    }
}

/// The section while a sign-in or sign-out runs: its step, the authorization
/// page while waiting there, and cancel.
fn present_operation(operation: &DingtalkOperation) -> ConnectorAccountDisplay {
    let step_key = step(operation);
    let authorizing = step_key == "step.authorizing" && operation.authorization_url.is_some();
    let mut buttons = vec![];
    if authorizing {
        buttons.push(ConnectorAccountButton {
            label: text("action.open"),
            command: ConnectorAccountCommand::Open,
            variant: Some(ConnectorAccountButtonVariant::Primary),
            confirm: None,
        });
    }
    if operation.cancellable {
        buttons.push(cancel_button());
    }
    let mut display =
        ConnectorAccountDisplay::new(ConnectorAccountPhase::Connecting, text(step_key));
    display.badge = Some(text("badge.connecting"));
    display.buttons = buttons;
    if authorizing {
        display.detail = Some(text("detail.authorizing"));
    }
    display
}

/// The signed-in user and organization as far as `auth status` reported them.
fn connected_detail(user_name: Option<&str>, corp_name: Option<&str>) -> LocalizedText {
    match (user_name, corp_name) {
        (None, _) => text("detail.connected"),
        (Some(name), None) => text_with("detail.connectedAs", &[("name", name)]),
        (Some(name), Some(org)) => text_with("detail.connectedIn", &[("name", name), ("org", org)]),
    }
}

fn failure_for(view: &DingtalkState) -> Option<ConnectorAccountFailure> {
    let failed = view
        .result
        .as_ref()
        .filter(|result| result.outcome == DingtalkOperationOutcome::Failed)?;
    Some(ConnectorAccountFailure {
        text: text(if failed.kind == DingtalkOperationKind::SignIn {
            "failed.signIn"
        } else {
            "failed"
        }),
        details: None,
    })
}

/// The account section for one host view. Diagnostic command/exit rows are not
/// invented here; `with_service_failure_details` applies the CLI-account
/// service's exact addition.
pub fn present_account(view: &DingtalkState) -> ConnectorAccountDisplay {
    if let Some(operation) = &view.operation {
        if operation.kind == DingtalkOperationKind::Check {
            let mut display = ConnectorAccountDisplay::new(
                ConnectorAccountPhase::Checking,
                text(if operation.phase == DingtalkOperationPhase::Downloading {
                    "step.downloading"
                } else {
                    "status.checking"
                }),
            );
            if operation.cancellable {
                display.buttons.push(cancel_button());
            }
            return display;
        }
        return present_operation(operation);
    }

    let failure = failure_for(view);
    let unavailable = |missing: bool| {
        let mut display = ConnectorAccountDisplay::new(
            ConnectorAccountPhase::Unavailable,
            text("status.unavailable"),
        );
        display.badge = Some(text("badge.unavailable"));
        display.buttons = vec![ConnectorAccountButton {
            label: text("action.retry"),
            command: start(DingtalkOperationKind::Check),
            variant: None,
            confirm: None,
        }];
        display.detail = Some(text(if missing {
            "detail.missing"
        } else {
            "detail.unavailable"
        }));
        display.failure = failure.clone();
        display
    };

    match &view.account {
        DingtalkAccountState::Unchecked => {
            if failure.is_none() {
                ConnectorAccountDisplay::new(
                    ConnectorAccountPhase::Checking,
                    text("status.checking"),
                )
            } else {
                unavailable(false)
            }
        }
        DingtalkAccountState::NotInstalled => unavailable(true),
        DingtalkAccountState::Unverified => unavailable(false),
        DingtalkAccountState::SignedOut => {
            let mut display = ConnectorAccountDisplay::new(
                ConnectorAccountPhase::Disconnected,
                text("status.disconnected"),
            );
            display.badge = Some(text("badge.disconnected"));
            display.buttons = vec![ConnectorAccountButton {
                label: text("action.connect"),
                command: start(DingtalkOperationKind::SignIn),
                variant: Some(ConnectorAccountButtonVariant::Primary),
                confirm: None,
            }];
            display.connect = Some(start(DingtalkOperationKind::SignIn));
            display.detail = Some(text("detail.disconnected"));
            display.failure = failure;
            display
        }
        DingtalkAccountState::Connected {
            user_name,
            corp_name,
        } => {
            let mut display = ConnectorAccountDisplay::new(
                ConnectorAccountPhase::Connected,
                text("status.connected"),
            );
            display.badge = Some(text("badge.connected"));
            display.buttons = vec![
                ConnectorAccountButton {
                    label: text("action.addAccount"),
                    command: start(DingtalkOperationKind::SignIn),
                    variant: None,
                    confirm: None,
                },
                ConnectorAccountButton {
                    label: text("action.signOut"),
                    command: start(DingtalkOperationKind::SignOut),
                    variant: None,
                    confirm: Some(ConnectorAccountConfirmation {
                        title: text("signOut.title"),
                        body: text("signOut.body"),
                        label: text("action.signOut"),
                    }),
                },
            ];
            display.detail = Some(connected_detail(user_name.as_deref(), corp_name.as_deref()));
            display.failure = failure;
            display
        }
    }
}

/// Add the diagnostic rows the CLI-account service appends to presenter failure
/// copy when a command and exit code are known.
pub fn with_service_failure_details(
    mut display: ConnectorAccountDisplay,
    view: &DingtalkState,
) -> ConnectorAccountDisplay {
    let Some(result) = &view.result else {
        return display;
    };
    let (Some(failure), Some(command_failure)) = (&mut display.failure, &result.failure) else {
        return display;
    };
    failure.details = Some(vec![
        command_failure.command.as_str().to_string(),
        format!("exit {}", command_failure.exit_code),
    ]);
    display
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u036a::types::{
        DingtalkCommand, DingtalkCommandFailure, DingtalkOperationResult,
    };

    fn op(
        kind: DingtalkOperationKind,
        phase: DingtalkOperationPhase,
        cancellable: bool,
    ) -> DingtalkOperation {
        DingtalkOperation {
            id: "op".into(),
            kind,
            phase,
            cancellable,
            authorization_url: None,
        }
    }

    #[test]
    fn signed_out_offers_primary_connect() {
        let shown = present_account(&DingtalkState {
            account: DingtalkAccountState::SignedOut,
            operation: None,
            result: None,
        });
        assert_eq!(shown.phase, ConnectorAccountPhase::Disconnected);
        assert_eq!(shown.buttons.len(), 1);
        assert_eq!(
            shown.buttons[0].variant,
            Some(ConnectorAccountButtonVariant::Primary)
        );
        assert_eq!(shown.connect, Some(start(DingtalkOperationKind::SignIn)));
        assert_eq!(
            shown.detail.unwrap()["zh"],
            "登录已加入组织的钉钉账号后，就可以在对话中使用日程、待办、文档、AI 表格、群聊和通讯录等功能。组织管理员需要先在钉钉开发者后台开启 CLI 访问；未开启时，可以在授权页向管理员申请。"
        );
    }

    #[test]
    fn connected_detail_interpolates_name_and_org_per_locale() {
        let shown = present_account(&DingtalkState {
            account: DingtalkAccountState::Connected {
                user_name: Some("测试用户".into()),
                corp_name: Some("测试组织".into()),
            },
            operation: None,
            result: None,
        });
        assert_eq!(
            shown.detail.as_ref().unwrap()["zh"],
            "已登录为 测试组织 的 测试用户。可以在对话中直接请 Agent 使用钉钉。"
        );
        assert_eq!(
            shown.detail.as_ref().unwrap()["en"],
            "Signed in as 测试用户 at 测试组织. Ask the agent to use DingTalk directly in a conversation."
        );
        assert_eq!(shown.buttons.len(), 2);
        assert!(shown.buttons[1].confirm.is_some());
    }

    #[test]
    fn authorizing_offers_open_then_cancel() {
        let mut operation = op(
            DingtalkOperationKind::SignIn,
            DingtalkOperationPhase::Authorizing,
            true,
        );
        operation.authorization_url = Some("https://login.dingtalk.com/oauth2/auth".into());
        let shown = present_account(&DingtalkState {
            account: DingtalkAccountState::SignedOut,
            operation: Some(operation),
            result: None,
        });
        assert_eq!(shown.buttons.len(), 2);
        assert_eq!(shown.buttons[0].command, ConnectorAccountCommand::Open);
        assert_eq!(shown.buttons[1].command, ConnectorAccountCommand::Cancel);
    }

    #[test]
    fn service_failure_details_are_command_and_exit_only() {
        let view = DingtalkState {
            account: DingtalkAccountState::Unchecked,
            operation: None,
            result: Some(DingtalkOperationResult {
                id: "op".into(),
                kind: DingtalkOperationKind::Check,
                outcome: DingtalkOperationOutcome::Failed,
                failure: Some(DingtalkCommandFailure {
                    command: DingtalkCommand::AuthStatus,
                    exit_code: 1,
                }),
            }),
        };
        let shown = with_service_failure_details(present_account(&view), &view);
        assert_eq!(
            shown.failure.unwrap().details.unwrap(),
            vec!["auth-status", "exit 1"]
        );
    }
}
