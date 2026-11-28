//! Platform-neutral command execution and surface projections.

use std::sync::Arc;

use dsh_prelude::futures::future::BoxFuture;
use dsh_ui_prelude::Locale;

use super::locales;
use super::registry::ConnectorAccountError;
use super::state::{BrowserAccounts, authorization_page_allowed};
use super::types::{
    ConnectorAccountCommand, ConnectorAccountEntry, ConnectorAccountFailure, ConnectorAccountPhase,
    ConnectorOperationId,
};

/// Client transport used by command execution. Errors represent both Remote refusals and calls
/// that did not finish; the surface reports the single retryable failure notice for either case.
pub trait AccountCommandPort: Send + Sync {
    fn start(
        &self,
        key: String,
        operation: String,
    ) -> BoxFuture<'static, Result<ConnectorOperationId, ConnectorAccountError>>;
    fn cancel(
        &self,
        key: String,
        id: ConnectorOperationId,
    ) -> BoxFuture<'static, Result<(), ConnectorAccountError>>;
}

pub type SharedAccountCommandPort = Arc<dyn AccountCommandPort>;

/// Per-mounted-surface pending state. Like the React hook's ref, a second gesture is ignored
/// immediately rather than only after the next render/frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountCommandState {
    busy: bool,
}

impl AccountCommandState {
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// Begin a call unless one is already pending. Returns false for an ignored repeat gesture.
    pub(crate) fn begin(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        true
    }

    pub(crate) fn finish(&mut self) {
        self.busy = false;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandRunOutcome {
    Started(ConnectorOperationId),
    Cancelled,
    OpenAuthorization(String),
    NoOperation,
    Busy,
    Failed,
}

/// Run a button's command against the Host. Start and cancel use the injected port; open returns
/// the already validated page for the native adapter to pass to the OS opener.
pub async fn run_account_command(
    port: &dyn AccountCommandPort,
    browser: &mut BrowserAccounts,
    pending: &mut AccountCommandState,
    entry: &ConnectorAccountEntry,
    command: &ConnectorAccountCommand,
) -> CommandRunOutcome {
    match command {
        ConnectorAccountCommand::Start { operation } => {
            if pending.busy {
                return CommandRunOutcome::Busy;
            }
            pending.busy = true;
            let answer = port.start(entry.key.clone(), operation.clone()).await;
            pending.busy = false;
            match answer {
                Ok(id) => {
                    browser.follow(&entry.key, id.clone());
                    CommandRunOutcome::Started(id)
                }
                Err(_) => {
                    browser.failed();
                    CommandRunOutcome::Failed
                }
            }
        }
        ConnectorAccountCommand::Cancel => {
            let Some(operation) = &entry.operation else {
                return CommandRunOutcome::NoOperation;
            };
            if pending.busy {
                return CommandRunOutcome::Busy;
            }
            pending.busy = true;
            let answer = port.cancel(entry.key.clone(), operation.id.clone()).await;
            pending.busy = false;
            match answer {
                Ok(()) => CommandRunOutcome::Cancelled,
                Err(_) => {
                    browser.failed();
                    CommandRunOutcome::Failed
                }
            }
        }
        ConnectorAccountCommand::Open => entry
            .operation
            .as_ref()
            .and_then(|operation| operation.authorization_url.as_ref())
            .filter(|url| authorization_page_allowed(url))
            .cloned()
            .map_or(CommandRunOutcome::NoOperation, |url| {
                CommandRunOutcome::OpenAuthorization(url)
            }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateDotState {
    Ongoing,
    Done,
    Idle,
    Warning,
}

pub fn state_dot_state(phase: ConnectorAccountPhase) -> StateDotState {
    match phase {
        ConnectorAccountPhase::Checking | ConnectorAccountPhase::Connecting => {
            StateDotState::Ongoing
        }
        ConnectorAccountPhase::Connected => StateDotState::Done,
        ConnectorAccountPhase::Disconnected => StateDotState::Idle,
        ConnectorAccountPhase::Unavailable => StateDotState::Warning,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeTone {
    Outline,
    Info,
    Success,
    Warning,
}

pub fn badge_tone(phase: ConnectorAccountPhase) -> BadgeTone {
    match phase {
        ConnectorAccountPhase::Checking | ConnectorAccountPhase::Disconnected => BadgeTone::Outline,
        ConnectorAccountPhase::Connecting => BadgeTone::Info,
        ConnectorAccountPhase::Connected => BadgeTone::Success,
        ConnectorAccountPhase::Unavailable => BadgeTone::Warning,
    }
}

/// Compose the exact alert text: guidance, one literal space, then localized diagnostics joined
/// with the middle-dot separator. Undefined and empty diagnostic lists both leave guidance alone.
pub fn failure_alert_text(
    failure: &ConnectorAccountFailure,
    locale: Locale,
    resolve: impl Fn(&super::types::LocalizedText) -> String,
) -> String {
    let mut text = resolve(&failure.text);
    let details = failure.details.as_deref().unwrap_or(&[]);
    if !details.is_empty() {
        text.push(' ');
        text.push_str(&locales::failure_details(locale, details));
    }
    text
}

/// The badge appears on enabled bundle subjects (including one of their rows), never on item subjects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginsBadgeSubject {
    Bundle { package_name: String, enabled: bool },
    Row { package_name: String, enabled: bool },
    Item,
}

impl PluginsBadgeSubject {
    pub fn account_package_name(&self) -> Option<&str> {
        match self {
            Self::Bundle {
                package_name,
                enabled,
            }
            | Self::Row {
                package_name,
                enabled,
            } => enabled.then_some(package_name.as_str()),
            Self::Item => None,
        }
    }
}

/// Activation waits while checking/connecting, appears only while disconnected, and dismisses
/// itself once connected or unavailable.
pub fn activation_visible(phase: ConnectorAccountPhase) -> bool {
    phase == ConnectorAccountPhase::Disconnected
}

pub fn activation_auto_dismisses(phase: ConnectorAccountPhase) -> bool {
    matches!(
        phase,
        ConnectorAccountPhase::Connected | ConnectorAccountPhase::Unavailable
    )
}
