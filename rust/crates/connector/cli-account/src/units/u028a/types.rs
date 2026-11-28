//! Shared CLI-account connector data types.
//!
//! These types mirror the credential-free wire shapes of
//! `packages/connector/cli-account` and the connector-account registry it
//! plugs into. Optional fields are omitted in JSON exactly where the
//! TypeScript objects omit their properties.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::tokio::sync::watch;

/// Identifies one Host-owned account operation across the surfaces that show it.
pub type ConnectorOperationId = String;

/// Localized text by language. English is the fallback language and is therefore
/// rewritten to the English rendering even when dictionary iteration order differs.
pub type LocalizedText = BTreeMap<String, String>;

/// The last command a failed operation ran and its exit code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliCommandFailure<Command = String> {
    /// The plugin's identifier for the command, not its native arguments.
    pub command: Command,
    /// The observed exit code; `None` when running the command yielded none.
    pub exit_code: Option<i32>,
}

/// The account operation in progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorOperation<Kind, Phase> {
    pub id: ConnectorOperationId,
    pub kind: Kind,
    pub phase: Phase,
    /// Whether the source cancels the operation in its current phase.
    pub cancellable: bool,
    /// The page the user authorizes in, while the operation waits for one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

/// The outcome of a finished operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectorOperationOutcome {
    Succeeded,
    Cancelled,
    Failed,
}

/// The most recent finished operation, kept until another one starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorOperationResult<Kind, Failure = Value> {
    pub id: ConnectorOperationId,
    pub kind: Kind,
    pub outcome: ConnectorOperationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
}

/// Phases of one operation as the CLI account service reports them. The service's
/// own `checking` and `cancelling` phases surround the plugin's phases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliOperationPhase<Phase> {
    Plugin(Phase),
    Checking,
    Cancelling,
}

impl<Phase: Serialize> Serialize for CliOperationPhase<Phase> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Plugin(phase) => phase.serialize(serializer),
            Self::Checking => serializer.serialize_str("checking"),
            Self::Cancelling => serializer.serialize_str("cancelling"),
        }
    }
}

impl<'de, Phase> Deserialize<'de> for CliOperationPhase<Phase>
where
    Phase: serde::de::DeserializeOwned,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        if value.as_str() == Some("checking") {
            return Ok(Self::Checking);
        }
        if value.as_str() == Some("cancelling") {
            return Ok(Self::Cancelling);
        }
        Phase::deserialize(value)
            .map(Self::Plugin)
            .map_err(serde::de::Error::custom)
    }
}

impl<Phase> CliOperationPhase<Phase> {
    pub fn is_checking(&self) -> bool {
        matches!(self, Self::Checking)
    }
}

/// The complete credential-free account view of a CLI app plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(bound(
    serialize = "Account: Serialize, Kind: Serialize, Phase: Serialize, Command: Serialize",
    deserialize = "Account: Deserialize<'de>, Kind: Deserialize<'de>, Phase: serde::de::DeserializeOwned, Command: Deserialize<'de>"
))]
pub struct CliAccountView<Account, Kind, Phase, Command = String> {
    /// The account as the source last published it.
    pub account: Account,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<ConnectorOperation<Kind, CliOperationPhase<Phase>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<ConnectorOperationResult<Kind, CliCommandFailure<Command>>>,
}

/// One operation a page button may start, with the notice shown after success.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountOperation<Kind> {
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}

/// What the Plugins page shows about an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Start one of the operations the account registered as page actions.
    Start { operation: String },
    /// Cancel the operation in progress when it is cancellable.
    Cancel,
    /// Open the current operation's authorization page again in this browser.
    Open,
}

/// The activation prompt's Connect command: only starting a registered
/// operation is representable, matching the connector-account wire contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ConnectorAccountConnectCommand {
    Start { operation: String },
}

/// The question a button asks before it runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountConfirmation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub label: LocalizedText,
}

/// One button in the account section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountButton {
    pub label: LocalizedText,
    pub command: ConnectorAccountCommand,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<ConnectorAccountButtonVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConnectorAccountConfirmation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectorAccountButtonVariant {
    Primary,
    Ghost,
}

/// One extra row under the status line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountNote {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<ConnectorAccountButton>,
}

/// A failed operation as the section reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountFailure {
    /// The registrant's recovery guidance.
    pub text: LocalizedText,
    /// Untranslated diagnostic items shown after the guidance in order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<String>>,
}

/// What the account section shows for the current view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountDisplay {
    pub phase: ConnectorAccountPhase,
    pub status: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<LocalizedText>,
    pub buttons: Vec<ConnectorAccountButton>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect: Option<ConnectorAccountConnectCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<LocalizedText>,
    pub notes: Vec<ConnectorAccountNote>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<ConnectorAccountFailure>,
}

/// Fixed text of one plugin's account section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    pub hint: LocalizedText,
    pub activation: ConnectorAccountActivationCopy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectorAccountActivationCopy {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub connect: LocalizedText,
}

/// Reason attached to a cancellation token. Timeout reasons keep their
/// capability-owned code and elapsed deadline so the executor can classify them
/// without inspecting display text.
#[derive(Debug, Clone, PartialEq)]
pub struct CliCancellationReason {
    pub message: String,
    pub timeout_code: Option<String>,
    pub timeout_ms: Option<f64>,
}

impl CliCancellationReason {
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            timeout_code: None,
            timeout_ms: None,
        }
    }

    pub fn timeout(code: impl Into<String>, timeout_ms: f64) -> Self {
        let code = code.into();
        Self {
            message: format!("{code} after {timeout_ms}ms"),
            timeout_code: Some(code),
            timeout_ms: Some(timeout_ms),
        }
    }

    pub fn is_timeout(&self, code: &str) -> bool {
        self.timeout_code.as_deref() == Some(code)
    }
}

impl fmt::Display for CliCancellationReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug)]
struct CancellationState {
    sender: watch::Sender<Option<CliCancellationReason>>,
    aborted: AtomicBool,
    reason: Mutex<Option<CliCancellationReason>>,
}

/// Cloneable cancellation signal with AbortSignal-like first-reason-wins semantics.
#[derive(Debug, Clone)]
pub struct CliCancellationToken {
    state: Arc<CancellationState>,
}

impl Default for CliCancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CliCancellationToken {
    pub fn new() -> Self {
        let (sender, _) = watch::channel(None);
        Self {
            state: Arc::new(CancellationState {
                sender,
                aborted: AtomicBool::new(false),
                reason: Mutex::new(None),
            }),
        }
    }

    /// Create a token cancelled when any parent is cancelled. The winning parent
    /// supplies the exact reason; fusion never reclassifies caller cancellation.
    pub fn any(parents: impl IntoIterator<Item = CliCancellationToken>) -> Self {
        let fused = Self::new();
        let parents: Vec<CliCancellationToken> = parents.into_iter().collect();
        // `AbortSignal.any` is already aborted at construction when any source is.
        // Preserve that synchronous state before installing asynchronous propagation.
        for parent in &parents {
            if let Some(reason) = parent.reason() {
                fused.cancel(reason);
                break;
            }
        }
        for parent in parents {
            let child = fused.clone();
            dsh_prelude::tokio::spawn(async move {
                parent.cancelled().await;
                if let Some(reason) = parent.reason() {
                    child.cancel(reason);
                } else {
                    child.cancel(CliCancellationReason::message("operation cancelled"));
                }
            });
        }
        fused
    }

    /// Cancel with a reason. The first reason wins, matching AbortSignal.
    pub fn cancel(&self, reason: CliCancellationReason) {
        if self.state.aborted.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut slot) = self.state.reason.lock() {
            *slot = Some(reason.clone());
        }
        let _ = self.state.sender.send(Some(reason));
    }

    pub fn cancel_message(&self, message: impl Into<String>) {
        self.cancel(CliCancellationReason::message(message));
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> Option<CliCancellationReason> {
        self.state
            .reason
            .lock()
            .ok()
            .and_then(|reason| reason.clone())
    }

    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut receiver = self.state.sender.subscribe();
        let _ = receiver.wait_for(Option::is_some).await;
    }

    /// Return the cancellation reason as an error when aborted.
    pub fn throw_if_aborted(&self) -> Result<(), CliCancellationReason> {
        match self.reason() {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_keeps_the_first_reason() {
        let token = CliCancellationToken::new();
        token.cancel_message("first");
        token.cancel_message("second");
        assert_eq!(token.reason().unwrap().message, "first");
    }

    #[test]
    fn service_phases_use_their_lowercase_wire_names() {
        assert_eq!(
            serde_json::to_value(CliOperationPhase::<String>::Checking).unwrap(),
            serde_json::json!("checking")
        );
        assert_eq!(
            serde_json::to_value(CliOperationPhase::<String>::Cancelling).unwrap(),
            serde_json::json!("cancelling")
        );
        assert_eq!(
            serde_json::to_value(CliOperationPhase::Plugin("authorizing".to_string())).unwrap(),
            serde_json::json!("authorizing")
        );
        assert_eq!(
            serde_json::from_value::<CliOperationPhase<String>>(serde_json::json!("checking"))
                .unwrap(),
            CliOperationPhase::Checking
        );
        assert_eq!(
            serde_json::from_value::<CliOperationPhase<String>>(serde_json::json!("authorizing"))
                .unwrap(),
            CliOperationPhase::Plugin("authorizing".to_string())
        );
    }

    #[test]
    fn operation_json_omits_absent_link() {
        let operation = ConnectorOperation {
            id: "id".to_string(),
            kind: "check",
            phase: "checking",
            cancellable: false,
            authorization_url: None,
        };
        assert_eq!(
            serde_json::to_value(operation).unwrap(),
            serde_json::json!({
                "id": "id", "kind": "check", "phase": "checking", "cancellable": false
            })
        );
    }
}
