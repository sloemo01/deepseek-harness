//! DingTalk connector migration unit `u036a`.
//!
//! Deep port of `packages/connector/dingtalk`: strict dws account status
//! projection, sign-in/sign-out operation semantics, exact Plugins-page
//! presentation and localization, pinned dws release download/verification,
//! archive extraction, cache publication/pruning, and plugin registration
//! composition. UI-facing models are platform-neutral; no browser or HTML shim
//! is involved.
//!
//! Cross-lane facades defined locally:
//! - `account::DingtalkOperationControl` adapts the CLI-account operation
//!   service (`stage`, `offer`, `run`, `publish`).
//! - `account::DingtalkAbortSignal` adapts host cancellation.
//! - `release::DingtalkLogger` adapts Cordis warning logging.
//! Integration must wire these facades, the filesystem-skill provider, and
//! effect disposal without changing the visible contracts.

pub mod account;
pub mod locales;
pub mod plugin;
pub mod presentation;
pub mod release;
pub mod types;

pub use account::{
    CliCommandResult, DingtalkAbortSignal, DingtalkLineHandler, DingtalkOperationControl,
    DingtalkOperationError, DingtalkPerformer, DingtalkRelease, DingtalkRunOptions, DingtalkStream,
    authorization_link, parse_status, perform_with, read_account, read_profile,
};
pub use locales::{LANGUAGES, dictionaries, dictionary, interpolate, localized};
pub use plugin::{
    CliPathContext, Config, DingtalkAccountPerform, DingtalkAccountRegistration, DingtalkApplyPlan,
    DingtalkCliAccountRegistrationInput, DingtalkEffect, DingtalkPluginEffects,
    DingtalkPluginPorts, DingtalkRegistrationSpec, DingtalkSkillFilesystemConfig,
    DwsAccountPerformer, INJECT, MAX_TIMER_DELAY_MS, NAME, apply, apply_plan,
    cli_path_context_text, executable_for_platform, parsed_url,
};
pub use presentation::{
    ConnectorAccountActivation, ConnectorAccountButton, ConnectorAccountButtonVariant,
    ConnectorAccountCommand, ConnectorAccountConfirmation, ConnectorAccountCopy,
    ConnectorAccountDisplay, ConnectorAccountFailure, ConnectorAccountOperation,
    ConnectorAccountPhase, DINGTALK_PACKAGE, LocalizedText, copy, operations, present_account,
    with_service_failure_details,
};
pub use release::{
    DWS_RELEASE, DingtalkLogger, DingtalkProfile, DwsArchive, DwsRelease, DwsReleaseError,
    DwsReleaseManifest, DwsReleaseOptions, NoopLogger, PROGRAM, SKILL_ENTRY, dingtalk_cache_path,
    executable_file_name, host_executable_file_name, host_platform_key, unpack_executable,
    unpack_skills, unpack_tar_gz,
};
pub use types::{
    DingtalkAccountState, DingtalkCommand, DingtalkCommandFailure, DingtalkOperation,
    DingtalkOperationKind, DingtalkOperationOutcome, DingtalkOperationPhase,
    DingtalkOperationResult, DingtalkPhase, DingtalkState, DwsStatus,
};
