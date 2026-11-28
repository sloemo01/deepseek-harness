//! Connector-supplied account copy and registration data.

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Literal text or translations indexed by lowercase language id, with English as the fallback.
///
/// This mirrors `LocalizedText` from the package-manifest crate inside the unit boundary until
/// integration wiring can share that crate without changing this lane's locked dependency graph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum LocalizedText {
    Plain(String),
    Localized(HashMap<String, String>),
}

impl LocalizedText {
    /// The English fallback when present.
    pub fn english(&self) -> Option<&str> {
        match self {
            Self::Plain(text) => Some(text.as_str()),
            Self::Localized(map) => map.get("en").map(String::as_str),
        }
    }

    /// The value in one language, or for plain text that value for every language.
    pub fn language(&self, language: &str) -> Option<&str> {
        match self {
            Self::Plain(text) => Some(text.as_str()),
            Self::Localized(map) => map.get(language).map(String::as_str),
        }
    }
}

/// The prompt after the bundle is switched on while no account is connected.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct McpAccountActivationCopy {
    pub title: LocalizedText,
    pub body: LocalizedText,
}

/// The detail lines that name the connector's service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpAccountDetailCopy {
    pub disconnected: LocalizedText,
    pub waiting_browser: LocalizedText,
    pub authorizing: LocalizedText,
    pub connecting: LocalizedText,
    pub connected: LocalizedText,
    /// The service no longer accepts the grant.
    pub rejected: LocalizedText,
    /// The grant lacks a permission the server requires.
    pub scope: LocalizedText,
}

/// The sign-out confirmation, including what signing out removes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct McpAccountSignOutCopy {
    pub title: LocalizedText,
    pub body: LocalizedText,
}

/// What a connection and a sign-out report in the browser that started them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpAccountNoticeCopy {
    pub connected: LocalizedText,
    pub signed_out: LocalizedText,
}

/// The text that names the connector's service; shared text comes from this package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpAccountCopy {
    /// The section title, such as the service's account.
    pub title: LocalizedText,
    /// The connect button's label, which the activation prompt also uses.
    pub connect: LocalizedText,
    pub activation: McpAccountActivationCopy,
    pub detail: McpAccountDetailCopy,
    pub sign_out: McpAccountSignOutCopy,
    pub notice: McpAccountNoticeCopy,
}

/// One connector's account registration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpAccountRegistration {
    /// The name the connector registers its server under with the MCP manager.
    pub server: String,
    /// npm package whose bundle page carries the section and tag.
    pub package_name: String,
    pub copy: McpAccountCopy,
}
