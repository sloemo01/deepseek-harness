//! Platform-neutral Tencent Meeting account section presentation.

use serde::{Deserialize, Serialize};

use super::locales::{LocalizedText, TencentMeetingTextKey, keys};
use super::types::{
    ConnectorOperationOutcome, TencentMeetingCommandFailure, TencentMeetingOperation,
    TencentMeetingOperationKind, TencentMeetingOperationPhase, TencentMeetingSignIn,
    TencentMeetingState, UpstreamSkillsState,
};

/// What the Plugins page shows about an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectorAccountPhase {
    Checking,
    Connecting,
    Connected,
    Disconnected,
    Unavailable,
}

/// What a section button does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ConnectorAccountCommand {
    Start {
        operation: TencentMeetingOperationKind,
    },
    Cancel,
    Open,
}

pub const CHECK: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: TencentMeetingOperationKind::Check,
};
pub const SIGN_IN: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: TencentMeetingOperationKind::SignIn,
};
pub const SIGN_OUT: ConnectorAccountCommand = ConnectorAccountCommand::Start {
    operation: TencentMeetingOperationKind::SignOut,
};

/// The visual variant of one account-section button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConnectorAccountButtonVariant {
    Primary,
    Ghost,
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
    pub variant: Option<ConnectorAccountButtonVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConnectorAccountConfirmation>,
}

impl ConnectorAccountButton {
    pub fn new(label: LocalizedText, command: ConnectorAccountCommand) -> Self {
        Self {
            label,
            command,
            variant: None,
            confirm: None,
        }
    }
}

/// One extra row under the status line.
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

/// The section's activation prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountActivationCopy {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub connect: LocalizedText,
}

/// The section's fixed text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    pub hint: LocalizedText,
    pub activation: ConnectorAccountActivationCopy,
}

/// One operation a page button may start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectorAccountOperation {
    pub kind: TencentMeetingOperationKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}

/// The npm package whose bundle page carries the account section.
pub const TENCENT_MEETING_PACKAGE: &str = "@deepseek-ai/dsh-tencent-meeting";

/// List the operations the section's buttons start.
pub fn operations(
    text: impl Fn(TencentMeetingTextKey, &[(&str, &str)]) -> LocalizedText,
) -> Vec<ConnectorAccountOperation> {
    vec![
        ConnectorAccountOperation {
            kind: TencentMeetingOperationKind::Check,
            notice: None,
        },
        ConnectorAccountOperation {
            kind: TencentMeetingOperationKind::SignIn,
            notice: Some(text(keys::NOTICE_CONNECTED, &[])),
        },
        ConnectorAccountOperation {
            kind: TencentMeetingOperationKind::SignOut,
            notice: Some(text(keys::NOTICE_SIGNED_OUT, &[])),
        },
    ]
}

/// Write the section's title, hint, and activation prompt.
pub fn copy(
    text: impl Fn(TencentMeetingTextKey, &[(&str, &str)]) -> LocalizedText,
) -> ConnectorAccountCopy {
    ConnectorAccountCopy {
        title: text(keys::SECTION_TITLE, &[]),
        hint: text(keys::HINT, &[]),
        activation: ConnectorAccountActivationCopy {
            title: text(keys::ACTIVATION_TITLE, &[]),
            body: text(keys::ACTIVATION_BODY, &[]),
            connect: text(keys::ACTION_CONNECT, &[]),
        },
    }
}

/// The row that reports a guide that is not in place yet.
pub fn skills_notes(
    skills: UpstreamSkillsState,
    text: impl Fn(TencentMeetingTextKey, &[(&str, &str)]) -> LocalizedText,
) -> Vec<ConnectorAccountNote> {
    match skills {
        UpstreamSkillsState::Installed => Vec::new(),
        UpstreamSkillsState::Downloading => vec![ConnectorAccountNote {
            text: text(keys::SKILLS_DOWNLOADING, &[]),
            button: None,
        }],
        UpstreamSkillsState::Failed => vec![ConnectorAccountNote {
            text: text(keys::SKILLS_FAILED, &[]),
            button: Some(ConnectorAccountButton::new(
                text(keys::ACTION_RETRY, &[]),
                CHECK,
            )),
        }],
    }
}

/// The visible step of a sign-in or sign-out.
pub fn step(operation: &TencentMeetingOperation) -> TencentMeetingTextKey {
    if operation.kind == TencentMeetingOperationKind::SignOut {
        return keys::STEP_SIGNING_OUT;
    }
    if operation.phase == TencentMeetingOperationPhase::Authorizing {
        keys::STEP_AUTHORIZING
    } else {
        keys::STEP_CONNECTING
    }
}

/// The section while a sign-in or sign-out runs.
pub fn present_operation(
    operation: &TencentMeetingOperation,
    notes: Vec<ConnectorAccountNote>,
    text: impl Fn(TencentMeetingTextKey, &[(&str, &str)]) -> LocalizedText,
) -> ConnectorAccountDisplay {
    let step_key = step(operation);
    let authorizing = step_key == keys::STEP_AUTHORIZING && operation.authorization_url.is_some();
    let mut buttons = Vec::new();
    if authorizing {
        let mut open = ConnectorAccountButton::new(
            text(keys::ACTION_OPEN, &[]),
            ConnectorAccountCommand::Open,
        );
        open.variant = Some(ConnectorAccountButtonVariant::Primary);
        buttons.push(open);
    }
    if operation.cancellable {
        let mut cancel = ConnectorAccountButton::new(
            text(keys::ACTION_CANCEL, &[]),
            ConnectorAccountCommand::Cancel,
        );
        cancel.variant = Some(ConnectorAccountButtonVariant::Ghost);
        buttons.push(cancel);
    }
    ConnectorAccountDisplay {
        phase: ConnectorAccountPhase::Connecting,
        status: text(step_key, &[]),
        badge: Some(text(keys::BADGE_CONNECTING, &[])),
        buttons,
        connect: None,
        detail: authorizing.then(|| text(keys::DETAIL_AUTHORIZING, &[])),
        notes,
        failure: None,
    }
}

/// Format the untranslated diagnostic items the CLI-account service appends to a failure.
pub fn failure_details(failure: &TencentMeetingCommandFailure) -> Vec<String> {
    match failure.exit_code {
        Some(exit_code) => vec![
            failure.command.as_str().to_owned(),
            format!("exit {exit_code}"),
        ],
        None => vec![failure.command.as_str().to_owned()],
    }
}

/// Apply the CLI-account service's failure-detail decoration to a display produced
/// by [`present_account`]. This keeps the plugin presenter itself free of service data,
/// exactly as in the TypeScript composition.
pub fn with_failure_details(
    mut display: ConnectorAccountDisplay,
    failure: Option<&TencentMeetingCommandFailure>,
) -> ConnectorAccountDisplay {
    if let (Some(display_failure), Some(failure)) = (display.failure.as_mut(), failure) {
        display_failure.details = Some(failure_details(failure));
    }
    display
}

/// The account section for one Host view.
pub fn present_account(
    view: &TencentMeetingState,
    text: impl Fn(TencentMeetingTextKey, &[(&str, &str)]) -> LocalizedText,
) -> ConnectorAccountDisplay {
    let notes = skills_notes(view.account.skills, &text);
    if matches!(
        view.operation.as_ref().map(|operation| operation.kind),
        Some(TencentMeetingOperationKind::Check)
    ) {
        return ConnectorAccountDisplay {
            phase: ConnectorAccountPhase::Checking,
            status: text(keys::STATUS_CHECKING, &[]),
            badge: None,
            buttons: Vec::new(),
            connect: None,
            detail: None,
            notes,
            failure: None,
        };
    }
    if let Some(operation) = &view.operation {
        return present_operation(operation, notes, text);
    }

    let failed = matches!(
        view.result.as_ref().map(|result| result.outcome),
        Some(ConnectorOperationOutcome::Failed)
    );
    let failure = failed.then(|| ConnectorAccountFailure {
        text: text(keys::FAILED, &[]),
        details: None,
    });
    let unavailable = ConnectorAccountDisplay {
        phase: ConnectorAccountPhase::Unavailable,
        status: text(keys::STATUS_UNAVAILABLE, &[]),
        badge: Some(text(keys::BADGE_UNAVAILABLE, &[])),
        buttons: vec![ConnectorAccountButton::new(
            text(keys::ACTION_RETRY, &[]),
            CHECK,
        )],
        connect: None,
        detail: Some(text(keys::DETAIL_UNAVAILABLE, &[])),
        notes: notes.clone(),
        failure: failure.clone(),
    };

    match &view.account.sign_in {
        TencentMeetingSignIn::Unchecked => {
            if failed {
                unavailable
            } else {
                ConnectorAccountDisplay {
                    phase: ConnectorAccountPhase::Checking,
                    status: text(keys::STATUS_CHECKING, &[]),
                    badge: None,
                    buttons: Vec::new(),
                    connect: None,
                    detail: None,
                    notes,
                    failure: None,
                }
            }
        }
        TencentMeetingSignIn::Unverified => unavailable,
        TencentMeetingSignIn::SignedOut => {
            let mut connect = ConnectorAccountButton::new(text(keys::ACTION_CONNECT, &[]), SIGN_IN);
            connect.variant = Some(ConnectorAccountButtonVariant::Primary);
            ConnectorAccountDisplay {
                phase: ConnectorAccountPhase::Disconnected,
                status: text(keys::STATUS_DISCONNECTED, &[]),
                badge: Some(text(keys::BADGE_DISCONNECTED, &[])),
                buttons: vec![connect],
                connect: Some(SIGN_IN),
                detail: Some(text(keys::DETAIL_DISCONNECTED, &[])),
                notes,
                failure,
            }
        }
        TencentMeetingSignIn::Connected { user_name } => {
            let mut sign_out =
                ConnectorAccountButton::new(text(keys::ACTION_SIGN_OUT, &[]), SIGN_OUT);
            sign_out.confirm = Some(ConnectorAccountConfirmation {
                title: text(keys::SIGN_OUT_TITLE, &[]),
                body: text(keys::SIGN_OUT_BODY, &[]),
                label: text(keys::ACTION_SIGN_OUT, &[]),
            });
            ConnectorAccountDisplay {
                phase: ConnectorAccountPhase::Connected,
                status: text(keys::STATUS_CONNECTED, &[]),
                badge: Some(text(keys::BADGE_CONNECTED, &[])),
                buttons: vec![sign_out],
                connect: None,
                detail: Some(text(keys::DETAIL_CONNECTED, &[("name", user_name)])),
                notes,
                failure,
            }
        }
    }
}
