//! The WeCom authorization section the Plugins page shows for each Host view.

use crate::units::u033a::locales::{Text, WecomTextKey};
use crate::units::u033a::types::{
    LocalizedText, UpstreamSkillsState, WecomAuthorizationState, WecomCommandFailure,
    WecomOperation, WecomOperationKind, WecomOperationOutcome, WecomOperationPhase, WecomState,
};
use serde::{Deserialize, Serialize};

/// The npm package whose bundle page carries the authorization section.
pub const WECOM_PACKAGE: &str = "@deepseek-ai/dsh-wecom";

/// What the Plugins page shows about an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectorAccountPhase {
    Checking,
    Connecting,
    Connected,
    Disconnected,
    Unavailable,
}

/// What a section button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ConnectorAccountCommand {
    /// Start one of the operations the account registered as page actions.
    Start { operation: WecomOperationKind },
    /// Cancel the operation in progress when it is cancellable.
    Cancel,
    /// Open the current operation's authorization page again in this browser.
    Open,
}

pub const CHECK: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: WecomOperationKind::Check,
};
pub const CONNECT: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: WecomOperationKind::Connect,
};

/// The question a button asks before it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountConfirmation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    /// The confirm button's label.
    pub label: LocalizedText,
}

/// One button in the section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountButton {
    pub label: LocalizedText,
    pub command: ConnectorAccountCommand,
    /// Defaults to an outline button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<ConnectorAccountButtonVariant>,
    /// Ask first, for an action that changes the account outside DSH.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<Box<ConnectorAccountConfirmation>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectorAccountButtonVariant {
    Primary,
    Ghost,
}

/// One extra row under the status line, such as the linked app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountNote {
    pub text: LocalizedText,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<Box<ConnectorAccountButton>>,
}

/// A failed operation as the section reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountFailure {
    /// The registrant's recovery guidance.
    pub text: LocalizedText,
    /// Untranslated diagnostic items shown after the guidance in order. The
    /// CLI-account service adds these after this presenter returns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<String>>,
}

/// What the section shows for the current view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountDisplay {
    pub phase: ConnectorAccountPhase,
    pub status: LocalizedText,
    /// The tag beside the bundle title; absent while nothing is settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<LocalizedText>,
    pub buttons: Vec<ConnectorAccountButton>,
    /// What Connect in the activation prompt starts after opening the bundle page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<ConnectorAccountCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<LocalizedText>,
    pub notes: Vec<ConnectorAccountNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ConnectorAccountFailure>,
}

/// The section's fixed text that names the service or uses its wording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    /// The line under the section, such as where the account is shared or authorized.
    pub hint: LocalizedText,
    /// The prompt after the bundle is switched on while the account is disconnected.
    pub activation: ConnectorAccountActivationCopy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountActivationCopy {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub connect: LocalizedText,
}

/// One operation a page button may start, with the text its success reports in
/// the browser that started it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountOperation {
    pub kind: WecomOperationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}

/// List the operations the section's buttons start; binding a bot reports a
/// notice in the browser that started it.
pub fn operations(text: &Text<'_>) -> Vec<ConnectorAccountOperation> {
    vec![
        ConnectorAccountOperation {
            kind: WecomOperationKind::Check,
            notice: None,
        },
        ConnectorAccountOperation {
            kind: WecomOperationKind::Connect,
            notice: Some(text(WecomTextKey::NoticeConnected, None)),
        },
    ]
}

/// Write the section's title and hint, and the prompt after the bundle is
/// switched on while unauthorized.
pub fn copy(text: &Text<'_>) -> ConnectorAccountCopy {
    ConnectorAccountCopy {
        title: text(WecomTextKey::SectionTitle, None),
        hint: text(WecomTextKey::Hint, None),
        activation: ConnectorAccountActivationCopy {
            title: text(WecomTextKey::ActivationTitle, None),
            body: text(WecomTextKey::ActivationBody, None),
            connect: text(WecomTextKey::ActionConnect, None),
        },
    }
}

/// The row that reports guides that are not in place yet; a failed download
/// offers a check, which restarts it.
pub fn skills_notes(skills: UpstreamSkillsState, text: &Text<'_>) -> Vec<ConnectorAccountNote> {
    match skills {
        UpstreamSkillsState::Installed => Vec::new(),
        UpstreamSkillsState::Downloading => vec![ConnectorAccountNote {
            text: text(WecomTextKey::SkillsDownloading, None),
            button: None,
        }],
        UpstreamSkillsState::Failed => vec![ConnectorAccountNote {
            text: text(WecomTextKey::SkillsFailed, None),
            button: Some(Box::new(ConnectorAccountButton {
                label: text(WecomTextKey::ActionRetry, None),
                command: CHECK,
                variant: None,
                confirm: None,
            })),
        }],
    }
}

/// The bound bot's QR-code page and the operation's cancel, while an
/// authorization runs.
pub fn connecting_buttons(
    operation: &WecomOperation,
    text: &Text<'_>,
) -> Vec<ConnectorAccountButton> {
    let mut buttons = Vec::new();
    if operation.authorization_url.is_some() {
        buttons.push(ConnectorAccountButton {
            label: text(WecomTextKey::ActionOpen, None),
            command: ConnectorAccountCommand::Open,
            variant: Some(ConnectorAccountButtonVariant::Primary),
            confirm: None,
        });
    }
    if operation.cancellable {
        buttons.push(ConnectorAccountButton {
            label: text(WecomTextKey::ActionCancel, None),
            command: ConnectorAccountCommand::Cancel,
            variant: Some(ConnectorAccountButtonVariant::Ghost),
            confirm: None,
        });
    }
    buttons
}

fn failure_text(text: &Text<'_>) -> ConnectorAccountFailure {
    ConnectorAccountFailure {
        text: text(WecomTextKey::Failed, None),
        details: None,
    }
}

/// The authorization section for one Host view.
pub fn present_account(view: &WecomState, text: &Text<'_>) -> ConnectorAccountDisplay {
    let notes = skills_notes(view.account.skills, text);
    if let Some(operation) = &view.operation {
        if operation.kind == WecomOperationKind::Check {
            return ConnectorAccountDisplay {
                phase: ConnectorAccountPhase::Checking,
                status: text(WecomTextKey::StatusChecking, None),
                badge: None,
                buttons: Vec::new(),
                connect: None,
                detail: None,
                notes,
                failure: None,
            };
        }
        return ConnectorAccountDisplay {
            phase: ConnectorAccountPhase::Connecting,
            status: text(
                if operation.phase == WecomOperationPhase::Authorizing {
                    WecomTextKey::StepAuthorizing
                } else {
                    WecomTextKey::StepConnecting
                },
                None,
            ),
            badge: Some(text(WecomTextKey::BadgeConnecting, None)),
            buttons: connecting_buttons(operation, text),
            connect: None,
            detail: operation
                .authorization_url
                .as_ref()
                .map(|_| text(WecomTextKey::DetailAuthorizing, None)),
            notes,
            failure: None,
        };
    }

    let failed = view
        .result
        .as_ref()
        .is_some_and(|result| result.outcome == WecomOperationOutcome::Failed);
    let failure = failed.then(|| failure_text(text));
    match view.account.state {
        WecomAuthorizationState::Unchecked => {
            if !failed {
                ConnectorAccountDisplay {
                    phase: ConnectorAccountPhase::Checking,
                    status: text(WecomTextKey::StatusChecking, None),
                    badge: None,
                    buttons: Vec::new(),
                    connect: None,
                    detail: None,
                    notes,
                    failure: None,
                }
            } else {
                ConnectorAccountDisplay {
                    phase: ConnectorAccountPhase::Unavailable,
                    status: text(WecomTextKey::StatusUnavailable, None),
                    badge: Some(text(WecomTextKey::BadgeUnavailable, None)),
                    buttons: vec![ConnectorAccountButton {
                        label: text(WecomTextKey::ActionRetry, None),
                        command: CHECK,
                        variant: None,
                        confirm: None,
                    }],
                    connect: None,
                    detail: Some(text(WecomTextKey::DetailUnavailable, None)),
                    notes,
                    failure,
                }
            }
        }
        WecomAuthorizationState::Unauthorized => ConnectorAccountDisplay {
            phase: ConnectorAccountPhase::Disconnected,
            status: text(WecomTextKey::StatusDisconnected, None),
            badge: Some(text(WecomTextKey::BadgeDisconnected, None)),
            buttons: vec![ConnectorAccountButton {
                label: text(WecomTextKey::ActionConnect, None),
                command: CONNECT,
                variant: Some(ConnectorAccountButtonVariant::Primary),
                confirm: None,
            }],
            connect: Some(CONNECT),
            detail: Some(text(WecomTextKey::DetailDisconnected, None)),
            notes,
            failure,
        },
        WecomAuthorizationState::Authorized => {
            let mut all_notes = Vec::new();
            if let Some(bot_id) = &view.account.bot_id {
                all_notes.push(ConnectorAccountNote {
                    text: text(WecomTextKey::BotBound, Some(&[("id", bot_id.as_str())])),
                    button: None,
                });
            }
            all_notes.extend(notes);
            ConnectorAccountDisplay {
                phase: ConnectorAccountPhase::Connected,
                status: text(WecomTextKey::StatusConnected, None),
                badge: Some(text(WecomTextKey::BadgeConnected, None)),
                buttons: vec![ConnectorAccountButton {
                    label: text(WecomTextKey::ActionRebind, None),
                    command: CONNECT,
                    variant: None,
                    confirm: Some(Box::new(ConnectorAccountConfirmation {
                        title: text(WecomTextKey::RebindTitle, None),
                        body: text(WecomTextKey::RebindBody, None),
                        label: text(WecomTextKey::ActionRebind, None),
                    })),
                }],
                connect: None,
                detail: Some(text(WecomTextKey::DetailConnected, None)),
                notes: all_notes,
                failure,
            }
        }
    }
}

/// Diagnostic items the CLI-account service adds after the plugin presenter
/// returns: just the command when no exit code exists, otherwise command and
/// `exit <code>`.
pub fn failure_details(failure: &WecomCommandFailure) -> Vec<String> {
    match failure.exit_code {
        None => vec![failure.command.as_str().to_owned()],
        Some(exit_code) => vec![
            failure.command.as_str().to_owned(),
            format!("exit {exit_code}"),
        ],
    }
}

/// Apply the service-owned failure-details decoration to this plugin's display.
pub fn with_failure_details(
    mut display: ConnectorAccountDisplay,
    failure: Option<&WecomCommandFailure>,
) -> ConnectorAccountDisplay {
    if let (Some(display_failure), Some(command_failure)) = (&mut display.failure, failure) {
        display_failure.details = Some(failure_details(command_failure));
    }
    display
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u033a::locales::text;
    use crate::units::u033a::types::{
        WecomAccountState, WecomOperation, WecomOperationOutcome, WecomOperationResult,
    };

    fn unauthorized() -> WecomAccountState {
        WecomAccountState {
            state: WecomAuthorizationState::Unauthorized,
            bot_id: None,
            skills: UpstreamSkillsState::Installed,
        }
    }

    #[test]
    fn offers_the_next_step_for_each_state() {
        let shown = present_account(&WecomState::new(unauthorized()), &text);
        assert_eq!(shown.phase, ConnectorAccountPhase::Disconnected);
        assert_eq!(shown.connect, Some(CONNECT));
        assert_eq!(shown.buttons.len(), 1);
        assert_eq!(shown.buttons[0].command, CONNECT);
        assert_eq!(
            shown.buttons[0].variant,
            Some(ConnectorAccountButtonVariant::Primary)
        );
        assert_eq!(
            shown.buttons[0].label.get("zh").map(String::as_str),
            Some("连接企业微信")
        );

        let operation = WecomOperation {
            id: "op".into(),
            kind: WecomOperationKind::Connect,
            phase: WecomOperationPhase::Authorizing,
            cancellable: true,
            authorization_url: Some("https://work.weixin.qq.com/qr".into()),
        };
        let shown = present_account(
            &WecomState {
                account: unauthorized(),
                operation: Some(operation),
                result: None,
            },
            &text,
        );
        assert_eq!(shown.phase, ConnectorAccountPhase::Connecting);
        assert_eq!(
            shown
                .buttons
                .iter()
                .map(|button| button.command)
                .collect::<Vec<_>>(),
            vec![
                ConnectorAccountCommand::Open,
                ConnectorAccountCommand::Cancel
            ]
        );
        assert!(shown.detail.is_some());
    }

    #[test]
    fn connected_account_reports_the_bound_bot_before_skill_notes() {
        let shown = present_account(
            &WecomState::new(WecomAccountState {
                state: WecomAuthorizationState::Authorized,
                bot_id: Some("bot-1".into()),
                skills: UpstreamSkillsState::Failed,
            }),
            &text,
        );
        assert_eq!(shown.notes.len(), 2);
        assert_eq!(
            shown.notes[0].text.get("en").map(String::as_str),
            Some("Bound bot: bot-1")
        );
        assert!(shown.notes[1].button.is_some());
    }

    #[test]
    fn failed_unchecked_authorization_is_unavailable_and_retries() {
        let shown = present_account(
            &WecomState {
                account: WecomAccountState::unchecked(UpstreamSkillsState::Installed),
                operation: None,
                result: Some(WecomOperationResult {
                    id: "op".into(),
                    kind: WecomOperationKind::Check,
                    outcome: WecomOperationOutcome::Failed,
                    failure: Some(WecomCommandFailure {
                        command: crate::units::u033a::types::WecomCommand::AuthStatus,
                        exit_code: Some(1),
                    }),
                }),
            },
            &text,
        );
        assert_eq!(shown.phase, ConnectorAccountPhase::Unavailable);
        assert_eq!(shown.buttons[0].command, CHECK);
        let shown = with_failure_details(
            shown,
            Some(&WecomCommandFailure {
                command: crate::units::u033a::types::WecomCommand::AuthStatus,
                exit_code: Some(1),
            }),
        );
        assert_eq!(
            shown.failure.and_then(|failure| failure.details),
            Some(vec!["auth-status".to_owned(), "exit 1".to_owned()])
        );
    }

    #[test]
    fn fixed_copy_and_operations_match_registration_contract() {
        let copy = copy(&text);
        assert_eq!(
            copy.title.get("en").map(String::as_str),
            Some("WeCom authorization")
        );
        assert_eq!(
            copy.activation.connect.get("zh").map(String::as_str),
            Some("连接企业微信")
        );
        let operations = operations(&text);
        assert_eq!(operations.len(), 2);
        assert_eq!(operations[0].kind, WecomOperationKind::Check);
        assert!(operations[0].notice.is_none());
        assert_eq!(
            operations[1]
                .notice
                .as_ref()
                .and_then(|notice| notice.get("en"))
                .map(String::as_str),
            Some("WeCom authorized")
        );
    }
}
