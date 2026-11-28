//! Credential-free connector-account wire and presentation types.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::Locale;

/// Identifies one Host-owned account operation across the clients that show it.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct OperationId(pub String);

/// Source TypeScript name for [`OperationId`].
pub type ConnectorOperationId = OperationId;

impl From<&str> for OperationId {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}

impl From<String> for OperationId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

/// Literal text or translations indexed by lowercase language id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum LocalizedText {
    Plain(String),
    Localized(BTreeMap<String, String>),
}

impl LocalizedText {
    pub fn plain(text: impl Into<String>) -> Self {
        Self::Plain(text.into())
    }

    /// Resolve package text through the active language and the required English fallback.
    pub fn resolve(&self, locale: Locale) -> &str {
        match self {
            Self::Plain(text) => text,
            Self::Localized(map) => map
                .get(locale.code())
                .or_else(|| map.get("en"))
                .map(String::as_str)
                .unwrap_or(""),
        }
    }
}

impl From<&str> for LocalizedText {
    fn from(value: &str) -> Self {
        Self::Plain(value.into())
    }
}

impl From<String> for LocalizedText {
    fn from(value: String) -> Self {
        Self::Plain(value)
    }
}

/// The account operation in progress.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConnectorOperation {
    pub id: ConnectorOperationId,
    pub kind: String,
    pub phase: String,
    pub cancellable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

/// The most recent finished operation, kept until another one starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConnectorOperationResult {
    pub id: ConnectorOperationId,
    pub kind: String,
    pub outcome: ConnectorOperationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<dsh_prelude::serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ConnectorOperationOutcome {
    Succeeded,
    Cancelled,
    Failed,
}

/// The complete account view; observers reread it after each change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConnectorAccountView<Account> {
    pub account: Account,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<ConnectorOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<ConnectorOperationResult>,
}

/// What the Plugins page shows about an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ConnectorAccountPhase {
    Checking,
    Connecting,
    Connected,
    Disconnected,
    Unavailable,
}

/// What a section button does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "lowercase")]
pub enum ConnectorAccountCommand {
    Start { operation: String },
    Cancel,
    Open,
}

/// The question a button asks before it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountConfirmation {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub label: LocalizedText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ConnectorAccountButtonVariant {
    Primary,
    Ghost,
}

/// One button in the section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountButton {
    pub label: LocalizedText,
    pub command: ConnectorAccountCommand,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<ConnectorAccountButtonVariant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<ConnectorAccountConfirmation>,
}

/// One extra row under the status line, such as the linked app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountNote {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<ConnectorAccountButton>,
}

/// A failed operation as the section reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountFailure {
    pub text: LocalizedText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Vec<String>>,
}

/// What the section shows for the current view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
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

/// The section's fixed text and activation-prompt copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountCopy {
    pub title: LocalizedText,
    pub hint: LocalizedText,
    pub activation: ConnectorAccountActivationCopy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountActivationCopy {
    pub title: LocalizedText,
    pub body: LocalizedText,
    pub connect: LocalizedText,
}

/// The operation data the page receives; operation kind and registrant phase stay Host-owned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConnectorAccountOperationRef {
    pub id: ConnectorOperationId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
}

/// The result data the page receives; only successful registered operations carry notice text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConnectorAccountResultRef {
    pub id: ConnectorOperationId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}

/// One registered account as the Plugins page receives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConnectorAccountEntry {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_name: Option<String>,
    pub copy: ConnectorAccountCopy,
    pub display: ConnectorAccountDisplay,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<ConnectorAccountOperationRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<ConnectorAccountResultRef>,
}

/// Every registered account, as each change publishes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountsView {
    pub accounts: Vec<ConnectorAccountEntry>,
}

/// One operation a page button may start, with the text its success reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ConnectorAccountOperation {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<LocalizedText>,
}
