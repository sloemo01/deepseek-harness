//! Native Rust implementation of `packages/connector/wecom`.
//!
//! The unit keeps plugin-independent behavior platform-neutral: account
//! operation scripting, CLI location, pinned upstream-skill metadata,
//! registration data, localized copy, and the credential-free presentation
//! model consumed by a native settings/Plugins UI. GPUI rendering is owned by
//! the settings integration; this connector emits the same display model the
//! TypeScript presenter emits.

pub mod account;
pub mod directory;
pub mod locales;
pub mod plugin;
pub mod presentation;
pub mod skills;
pub mod types;

pub use account::{
    AuthShow, CancellationToken, CliCommandResult, CliRunOptions, OutputStream, WecomError,
    WecomGuides, WecomOperationControl, WecomPerformer, check, connect, parse_auth_show,
    parse_authorization_link, perform_with,
};
pub use directory::{
    DirectoryError, PROGRAM, executable_file_name, node_arch, node_platform, platform_directory,
    platform_package_name, platform_package_name_for, resolve_cli_executable,
    resolve_cli_executable_in, resolve_cli_executable_with_roots,
};
pub use locales::{
    DICTIONARIES, Text, WecomTextKey, dictionaries, interpolate, localized_text, text,
};
pub use plugin::{
    AppliedWecom, CliAccountHandleLike, CliAccountsServiceLike, CliPathContext, Config,
    ConfigError, INJECT, NAME, UpstreamSkillsHandleLike, UpstreamSkillsRegistration,
    UpstreamSkillsServiceLike, WatchEffect, WecomCliAccountRegistration, WecomPerform,
    WecomPluginError, account_registration, apply, apply_with_services, upstream_registration,
};
pub use presentation::{
    CHECK, CONNECT, ConnectorAccountActivationCopy, ConnectorAccountButton,
    ConnectorAccountButtonVariant, ConnectorAccountCommand, ConnectorAccountConfirmation,
    ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountFailure, ConnectorAccountNote,
    ConnectorAccountOperation, ConnectorAccountPhase, WECOM_PACKAGE, connecting_buttons, copy,
    failure_details, operations, present_account, skills_notes, with_failure_details,
};
pub use skills::{
    ENTRY_SKILL_CONTENT, PINNED_GUIDES, UpstreamSkillSelection, UpstreamSkillSet, WECOM_SKILLS,
    WECOM_SKILLS_BYTES, WECOM_SKILLS_COMMIT, WECOM_SKILLS_DIRECTORY, WECOM_SKILLS_LICENSE,
    WECOM_SKILLS_REPOSITORY, WECOM_SKILLS_SHA256, entry_path, entry_skill_body, indexed_guides,
    wecom_skills,
};
pub use types::{
    LocalizedText, UpstreamSkillsState, WecomAccountState, WecomAuthorizationState, WecomCommand,
    WecomCommandFailure, WecomOperation, WecomOperationKind, WecomOperationOutcome,
    WecomOperationPhase, WecomOperationResult, WecomPhase, WecomState,
};

/// Stable provider key used by the bundled skill and upstream registrations.
pub const PROVIDER: &str = NAME;
/// Stable npm package key used as the Plugins-page account key.
pub const PACKAGE_NAME: &str = WECOM_PACKAGE;
