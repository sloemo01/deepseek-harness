//! Feishu connector plugin: managed `lark-cli`, account operations, Plugins-page
//! presentation, localization, and the packaged entry skill.
//!
//! Cross-lane facades are intentionally narrow:
//! - [`account::AbortSignal`] stands in for the Host cancellation token until the
//!   subprocess/CLI-account lane lands its shared token type.
//! - [`account::FeishuOperationControl`] is the exact control surface the TypeScript
//!   CLI-account service supplies to plugin operations.
//! - [`plugin::FeishuPluginHost`] is the registration seam a Cordis integration
//!   adapter implements; this crate keeps plugin behavior independent of that host.

pub mod account;
pub mod cli;
pub mod locales;
pub mod plugin;
pub mod presentation;
pub mod skills;
pub mod types;

pub use account::{
    AbortSignal, Check, CliCommandResult, FeishuOperationControl, FeishuRunOptions, FeishuStream,
    LineObserver, perform,
};
pub use cli::{
    MANAGED_PACKAGE, MANAGED_PACKAGE_VERSION, PROGRAM, executable_file_name, parse_json,
    resolve_cli_executable,
};
pub use locales::{FeishuTextKey, LocalizedText, dictionaries, text};
pub use plugin::{Config, FeishuPluginHost, FeishuPluginSpec, apply, plugin_spec};
pub use presentation::{
    ConnectorAccountButton, ConnectorAccountCommand, ConnectorAccountConfirmation,
    ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountFailure, ConnectorAccountNote,
    ConnectorAccountOperation, ConnectorAccountPhase, FEISHU_PACKAGE, copy, operations,
    present_account,
};
pub use skills::{FeishuSkillProvider, PACKAGED_SKILL};
pub use types::{
    FeishuAccountState, FeishuAppId, FeishuCommand, FeishuCommandFailure, FeishuOperation,
    FeishuOperationKind, FeishuOperationPhase, FeishuOperationResult, FeishuOutcome, FeishuPhase,
    FeishuStage, FeishuState,
};

use std::error::Error;
use std::fmt::{Display, Formatter};

/// Error type whose display text is the externally visible plugin diagnostic.
/// Native command output is never copied into these messages because it may
/// contain credentials, matching the TypeScript service contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuError {
    message: String,
}

impl FeishuError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for FeishuError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for FeishuError {}
