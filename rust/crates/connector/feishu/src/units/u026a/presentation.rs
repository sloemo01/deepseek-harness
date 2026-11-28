//! The Feishu account section the Plugins page shows for each Host view.

use super::locales::{FeishuTextKey, LocalizedText};
use super::types::{
    FeishuAccountState, FeishuAppId, FeishuOperation, FeishuOperationKind, FeishuOperationPhase,
    FeishuOperationResult, FeishuOutcome, FeishuState,
};
use serde::{Deserialize, Serialize};

/// The npm package whose bundle page carries the account section.
pub const FEISHU_PACKAGE: &str = "@deepseek-ai/dsh-feishu";

/// Writes one Feishu text key in every shipped language.
pub type Text<'a> = dyn Fn(FeishuTextKey, &[(&str, &str)]) -> LocalizedText + 'a;

/// What the Plugins page shows about an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectorAccountPhase {
    Checking,
    Connecting,
    Connected,
    Disconnected,
    Unavailable,
}

/// What a section button does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ConnectorAccountCommand {
    Start { operation: FeishuOperationKind },
    Cancel,
    Open,
}

/// The question a button asks before it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountConfirmation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub label: LocalizedText,
}

/// One button in the section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountButton {
    pub label: LocalizedText,
    pub command: ConnectorAccountCommand,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<ConnectorButtonVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConnectorAccountConfirmation>,
}

/// Visual variants exactly named by the connector-account contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectorButtonVariant {
    Primary,
    Ghost,
}

/// One extra row under the status line, such as the linked app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountNote {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<ConnectorAccountButton>,
}

/// A failed operation as the section reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountFailure {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<String>>,
}

/// What the section shows for the current view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub notes: Vec<ConnectorAccountNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<ConnectorAccountFailure>,
}

impl ConnectorAccountDisplay {
    fn bare(phase: ConnectorAccountPhase, status: LocalizedText) -> Self {
        Self {
            phase,
            status,
            badge: None,
            buttons: Vec::new(),
            connect: None,
            detail: None,
            notes: Vec::new(),
            failure: None,
        }
    }
}

/// The section's fixed text that names the service or uses its wording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    pub hint: LocalizedText,
    pub activation: ConnectorAccountActivation,
}

/// Activation prompt copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountActivation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub connect: LocalizedText,
}

/// One operation a page button may start, with its success notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountOperation {
    pub kind: FeishuOperationKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}

const CHECK: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: FeishuOperationKind::Check,
};
const LINK_APP: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: FeishuOperationKind::LinkApp,
};
const SIGN_IN: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: FeishuOperationKind::SignIn,
};
const SIGN_OUT: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: FeishuOperationKind::SignOut,
};

/// List the operations the section's buttons start.
pub fn operations(text: &Text<'_>) -> Vec<ConnectorAccountOperation> {
    vec![
        ConnectorAccountOperation {
            kind: FeishuOperationKind::Check,
            notice: None,
        },
        ConnectorAccountOperation {
            kind: FeishuOperationKind::LinkApp,
            notice: Some(text(FeishuTextKey::NoticeAppLinked, &[])),
        },
        ConnectorAccountOperation {
            kind: FeishuOperationKind::SignIn,
            notice: Some(text(FeishuTextKey::NoticeConnected, &[])),
        },
        ConnectorAccountOperation {
            kind: FeishuOperationKind::SignOut,
            notice: Some(text(FeishuTextKey::NoticeSignedOut, &[])),
        },
    ]
}

/// Write the section's title, hint, and activation prompt.
pub fn copy(text: &Text<'_>) -> ConnectorAccountCopy {
    ConnectorAccountCopy {
        title: text(FeishuTextKey::SectionTitle, &[]),
        hint: text(FeishuTextKey::Hint, &[]),
        activation: ConnectorAccountActivation {
            title: text(FeishuTextKey::ActivationTitle, &[]),
            body: text(FeishuTextKey::ActivationBody, &[]),
            connect: text(FeishuTextKey::ActionConnect, &[]),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Configuring,
    Authorizing,
    Connecting,
    SigningOut,
}

impl Step {
    fn key(self) -> FeishuTextKey {
        match self {
            Self::Configuring => FeishuTextKey::StepConfiguring,
            Self::Authorizing => FeishuTextKey::StepAuthorizing,
            Self::Connecting => FeishuTextKey::StepConnecting,
            Self::SigningOut => FeishuTextKey::StepSigningOut,
        }
    }
}

fn step(operation: &FeishuOperation) -> Step {
    if operation.kind == FeishuOperationKind::SignOut {
        return Step::SigningOut;
    }
    match operation.phase {
        FeishuOperationPhase::Configuring => Step::Configuring,
        FeishuOperationPhase::Authorizing => Step::Authorizing,
        FeishuOperationPhase::SigningOut => Step::SigningOut,
        FeishuOperationPhase::Checking
        | FeishuOperationPhase::Verifying
        | FeishuOperationPhase::Cancelling => Step::Connecting,
    }
}

/// The section while an operation runs.
fn present_operation(operation: &FeishuOperation, text: &Text<'_>) -> ConnectorAccountDisplay {
    let current = step(operation);
    let mut buttons = Vec::new();
    if operation.authorization_url.is_some() {
        buttons.push(ConnectorAccountButton {
            label: text(FeishuTextKey::ActionOpen, &[]),
            command: ConnectorAccountCommand::Open,
            variant: Some(ConnectorButtonVariant::Primary),
            confirm: None,
        });
    }
    if operation.cancellable {
        buttons.push(ConnectorAccountButton {
            label: text(FeishuTextKey::ActionCancel, &[]),
            command: ConnectorAccountCommand::Cancel,
            variant: Some(ConnectorButtonVariant::Ghost),
            confirm: None,
        });
    }
    let guidance = if operation.authorization_url.is_none() {
        None
    } else {
        match current {
            Step::Configuring => Some(text(FeishuTextKey::DetailConfiguring, &[])),
            Step::Authorizing => Some(text(FeishuTextKey::DetailAuthorizing, &[])),
            Step::Connecting | Step::SigningOut => None,
        }
    };
    let mut display =
        ConnectorAccountDisplay::bare(ConnectorAccountPhase::Connecting, text(current.key(), &[]));
    display.badge = Some(text(FeishuTextKey::BadgeConnecting, &[]));
    display.buttons = buttons;
    display.detail = guidance;
    display
}

/// The row that names the linked app and replaces it after a confirmation.
fn app_notes(app_id: &FeishuAppId, text: &Text<'_>) -> Vec<ConnectorAccountNote> {
    vec![ConnectorAccountNote {
        text: text(FeishuTextKey::AppLinked, &[("id", app_id.as_str())]),
        button: Some(ConnectorAccountButton {
            label: text(FeishuTextKey::ActionReplaceApp, &[]),
            command: LINK_APP,
            variant: Some(ConnectorButtonVariant::Ghost),
            confirm: Some(ConnectorAccountConfirmation {
                title: text(FeishuTextKey::ReplaceAppTitle, &[]),
                body: text(FeishuTextKey::ReplaceAppBody, &[]),
                label: text(FeishuTextKey::ActionReplaceApp, &[]),
            }),
        }),
    }]
}

/// The last failed operation's guidance. The CLI-account service owns adding
/// command/exit-code details to `failure.details`.
fn failure_of(
    result: Option<&FeishuOperationResult>,
    text: &Text<'_>,
) -> Option<ConnectorAccountFailure> {
    let result = result?;
    if result.outcome != FeishuOutcome::Failed {
        return None;
    }
    Some(ConnectorAccountFailure {
        text: text(
            if result.kind == FeishuOperationKind::LinkApp {
                FeishuTextKey::FailedLinkApp
            } else {
                FeishuTextKey::Failed
            },
            &[],
        ),
        details: None,
    })
}

fn checking_display(text: &Text<'_>) -> ConnectorAccountDisplay {
    ConnectorAccountDisplay::bare(
        ConnectorAccountPhase::Checking,
        text(FeishuTextKey::StatusChecking, &[]),
    )
}

fn disconnected_display(
    account_detail: FeishuTextKey,
    action: FeishuTextKey,
    command: ConnectorAccountCommand,
    notes: Vec<ConnectorAccountNote>,
    failure: Option<ConnectorAccountFailure>,
    text: &Text<'_>,
) -> ConnectorAccountDisplay {
    let mut display = ConnectorAccountDisplay::bare(
        ConnectorAccountPhase::Disconnected,
        text(FeishuTextKey::StatusDisconnected, &[]),
    );
    display.badge = Some(text(FeishuTextKey::BadgeDisconnected, &[]));
    display.buttons = vec![ConnectorAccountButton {
        label: text(action, &[]),
        command: command.clone(),
        variant: Some(ConnectorButtonVariant::Primary),
        confirm: None,
    }];
    display.connect = Some(command);
    display.detail = Some(text(account_detail, &[]));
    display.notes = notes;
    display.failure = failure;
    display
}

/// The account section for one Host view.
pub fn present_account(view: &FeishuState, text: &Text<'_>) -> ConnectorAccountDisplay {
    if let Some(operation) = &view.operation {
        if operation.kind == FeishuOperationKind::Check {
            return checking_display(text);
        }
        return present_operation(operation, text);
    }
    let failure = failure_of(view.result.as_ref(), text);
    match &view.account {
        FeishuAccountState::Unchecked => checking_display(text),
        FeishuAccountState::Unconfigured => disconnected_display(
            FeishuTextKey::DetailNoApp,
            FeishuTextKey::ActionLinkApp,
            LINK_APP,
            Vec::new(),
            failure,
            text,
        ),
        FeishuAccountState::SignedOut { app_id } => disconnected_display(
            FeishuTextKey::DetailSignedOut,
            FeishuTextKey::ActionSignIn,
            SIGN_IN,
            app_notes(app_id, text),
            failure,
            text,
        ),
        FeishuAccountState::Unverified { app_id } => {
            let mut display = ConnectorAccountDisplay::bare(
                ConnectorAccountPhase::Unavailable,
                text(FeishuTextKey::StatusUnavailable, &[]),
            );
            display.badge = Some(text(FeishuTextKey::BadgeUnavailable, &[]));
            display.buttons = vec![ConnectorAccountButton {
                label: text(FeishuTextKey::ActionRetry, &[]),
                command: CHECK,
                variant: None,
                confirm: None,
            }];
            display.detail = Some(text(FeishuTextKey::DetailUnavailable, &[]));
            display.notes = app_notes(app_id, text);
            display.failure = failure;
            display
        }
        FeishuAccountState::Connected { app_id, user_name } => {
            let mut display = ConnectorAccountDisplay::bare(
                ConnectorAccountPhase::Connected,
                text(FeishuTextKey::StatusConnected, &[]),
            );
            display.badge = Some(text(FeishuTextKey::BadgeConnected, &[]));
            display.buttons = vec![ConnectorAccountButton {
                label: text(FeishuTextKey::ActionSignOut, &[]),
                command: SIGN_OUT,
                variant: None,
                confirm: Some(ConnectorAccountConfirmation {
                    title: text(FeishuTextKey::SignOutTitle, &[]),
                    body: text(FeishuTextKey::SignOutBody, &[]),
                    label: text(FeishuTextKey::ActionSignOut, &[]),
                }),
            }];
            display.detail = Some(match user_name {
                None => text(FeishuTextKey::DetailConnected, &[]),
                Some(name) => text(FeishuTextKey::DetailConnectedAs, &[("name", name)]),
            });
            display.notes = app_notes(app_id, text);
            display.failure = failure;
            display
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u026a::locales;
    use crate::units::u026a::types::FeishuCommand;

    fn zh(text: &LocalizedText) -> &str {
        text["zh"].as_str()
    }

    fn operation(kind: FeishuOperationKind, phase: FeishuOperationPhase) -> FeishuOperation {
        FeishuOperation {
            id: "op".into(),
            kind,
            phase,
            cancellable: false,
            authorization_url: None,
        }
    }

    fn signed_out() -> FeishuState {
        FeishuState {
            account: FeishuAccountState::SignedOut {
                app_id: FeishuAppId::new("cli_a"),
            },
            operation: None,
            result: None,
        }
    }

    #[test]
    fn links_an_app_first_then_signs_in_with_guidance_and_cancel() {
        let unconfigured = FeishuState {
            account: FeishuAccountState::Unconfigured,
            operation: None,
            result: None,
        };
        let shown = present_account(&unconfigured, &locales::text);
        assert_eq!(shown.phase, ConnectorAccountPhase::Disconnected);
        assert_eq!(shown.connect, Some(LINK_APP));
        assert_eq!(shown.buttons.len(), 1);
        assert_eq!(zh(&shown.buttons[0].label), "关联飞书应用");

        let mut linking = unconfigured.clone();
        let mut op = operation(
            FeishuOperationKind::LinkApp,
            FeishuOperationPhase::Configuring,
        );
        op.cancellable = true;
        linking.operation = Some(op.clone());
        let shown = present_account(&linking, &locales::text);
        assert_eq!(shown.phase, ConnectorAccountPhase::Connecting);
        assert!(shown.detail.is_none());
        assert_eq!(shown.buttons.len(), 1);
        assert_eq!(shown.buttons[0].command, ConnectorAccountCommand::Cancel);

        linking.operation = Some(FeishuOperation {
            authorization_url: Some("https://x.feishu.cn".into()),
            ..op
        });
        let shown = present_account(&linking, &locales::text);
        assert!(shown.detail.is_some());
        assert_eq!(shown.buttons.len(), 2);
        assert_eq!(shown.buttons[0].command, ConnectorAccountCommand::Open);
        assert_eq!(shown.buttons[1].command, ConnectorAccountCommand::Cancel);

        let mut signing = signed_out();
        signing.operation = Some(FeishuOperation {
            kind: FeishuOperationKind::SignIn,
            phase: FeishuOperationPhase::Authorizing,
            cancellable: true,
            authorization_url: Some("https://x.feishu.cn".into()),
            ..operation(
                FeishuOperationKind::SignIn,
                FeishuOperationPhase::Authorizing,
            )
        });
        let shown = present_account(&signing, &locales::text);
        assert_eq!(zh(&shown.status), "第 2 步：登录飞书账号");
        assert!(shown.detail.is_some());
    }

    #[test]
    fn checking_and_unverified_states_match_the_page_contract() {
        let mut check = signed_out();
        check.operation = Some(operation(
            FeishuOperationKind::Check,
            FeishuOperationPhase::Checking,
        ));
        let shown = present_account(&check, &locales::text);
        assert_eq!(shown.phase, ConnectorAccountPhase::Checking);
        assert!(shown.badge.is_none());

        let unverified = FeishuState {
            account: FeishuAccountState::Unverified {
                app_id: FeishuAppId::new("cli_a"),
            },
            operation: None,
            result: None,
        };
        let shown = present_account(&unverified, &locales::text);
        assert_eq!(shown.phase, ConnectorAccountPhase::Unavailable);
        assert_eq!(shown.buttons[0].command, CHECK);
        assert_eq!(shown.buttons[0].variant, None);
    }

    #[test]
    fn failures_and_connected_confirmation_match_the_page_contract() {
        let mut failed = signed_out();
        failed.result = Some(FeishuOperationResult {
            id: "op".into(),
            kind: FeishuOperationKind::LinkApp,
            outcome: FeishuOutcome::Failed,
            failure: Some(super::super::types::FeishuCommandFailure {
                command: FeishuCommand::ConfigInit,
                exit_code: Some(1),
            }),
        });
        let shown = present_account(&failed, &locales::text);
        assert!(shown.failure.is_some());
        assert!(shown.failure.as_ref().unwrap().details.is_none());

        let connected = FeishuState {
            account: FeishuAccountState::Connected {
                app_id: FeishuAppId::new("cli_a"),
                user_name: Some("张三".into()),
            },
            operation: None,
            result: None,
        };
        let shown = present_account(&connected, &locales::text);
        assert_eq!(shown.phase, ConnectorAccountPhase::Connected);
        assert_eq!(
            zh(shown.detail.as_ref().unwrap()),
            "已登录为 张三。可以在对话中直接请 Agent 使用飞书。"
        );
        assert!(shown.buttons[0].confirm.is_some());
        assert!(shown.notes[0].button.as_ref().unwrap().confirm.is_some());
    }

    #[test]
    fn copy_and_operations_name_every_notice() {
        let copied = copy(&locales::text);
        assert_eq!(zh(&copied.title), "飞书账号");
        let operations = operations(&locales::text);
        assert_eq!(operations.len(), 4);
        assert!(operations[0].notice.is_none());
        assert_eq!(
            zh(operations[1].notice.as_ref().unwrap()),
            "飞书应用已关联，下一步登录飞书账号"
        );
    }
}
