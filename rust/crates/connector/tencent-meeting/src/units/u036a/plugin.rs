//! Tencent Meeting plugin registration and Cordis-facing composition seam.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use super::account::{
    AbortSignal, TencentMeetingGuides, TencentMeetingOperationControl,
    TencentMeetingOperationError, perform_with,
};
use super::directory::{DirectoryError, PROGRAM, resolve_cli_executable};
use super::locales::text;
use super::presentation::{
    ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountOperation,
    TENCENT_MEETING_PACKAGE, copy, operations, present_account,
};
use super::skills::{UpstreamSkillSet, entry_skill_path, tmeet_skills};
use super::types::{
    TencentMeetingAccountState, TencentMeetingOperationKind, TencentMeetingPhase,
    TencentMeetingState, UpstreamSkillsState,
};

/// Plugin name.
pub const NAME: &str = "tencent-meeting";

/// Services the CLI's account and the entry skill register with.
pub const INJECT: [&str; 2] = ["cliAccounts", "upstreamSkills"];

/// Where tmeet and the upstream guide are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Absolute directory holding the `tmeet` executable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin_dir: Option<String>,
    /// Absolute directory holding the upstream guide at its repository paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<String>,
}

impl Config {
    /// Validate the optional directory fields exactly as the plugin schema does:
    /// omission is valid and the empty string is not.
    pub fn validate(&self) -> Result<(), String> {
        if self.bin_dir.as_deref() == Some("") {
            return Err("$.binDir expected string length >= 1 but got 0".into());
        }
        if self.skills_dir.as_deref() == Some("") {
            return Err("$.skillsDir expected string length >= 1 but got 0".into());
        }
        Ok(())
    }
}

/// The CLI the model runs by its absolute path and account operations run commands of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliPathContext {
    pub product: String,
    pub program: String,
    pub executable: PathBuf,
}

/// One plugin's packaged entry skill and the upstream files it indexes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSkillsPluginRegistration {
    pub name: String,
    pub entry: PathBuf,
    pub set: UpstreamSkillSet,
    #[serde(rename = "skillsDir", skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<PathBuf>,
}

pub type TencentMeetingPerform = Arc<
    dyn for<'a> Fn(
            TencentMeetingOperationKind,
            &'a (dyn TencentMeetingOperationControl + 'a),
            &'a AbortSignal,
        ) -> Pin<
            Box<dyn Future<Output = Result<(), TencentMeetingOperationError>> + Send + 'a>,
        > + Send
        + Sync,
>;

/// One CLI account registration after all plugin-specific text has been bound.
pub struct CliAccountPluginRegistration {
    pub name: String,
    pub package_name: String,
    pub cli: CliPathContext,
    pub account: TencentMeetingAccountState,
    pub check: TencentMeetingOperationKind,
    pub cancellable: Vec<TencentMeetingPhase>,
    pub authorization_hosts: Vec<String>,
    pub perform: TencentMeetingPerform,
    pub dictionaries: &'static [(&'static str, &'static [(&'static str, &'static str)])],
    pub operations: Vec<ConnectorAccountOperation>,
    pub copy: ConnectorAccountCopy,
    pub present: fn(&TencentMeetingState) -> ConnectorAccountDisplay,
}

/// The presenter with the plugin's own dictionaries bound.
pub fn present_with_dictionaries(view: &TencentMeetingState) -> ConnectorAccountDisplay {
    present_account(view, text)
}

/// The operations with the plugin's own dictionaries bound.
pub fn operations_with_dictionaries() -> Vec<ConnectorAccountOperation> {
    operations(text)
}

/// The fixed account-section copy with the plugin's own dictionaries bound.
pub fn copy_with_dictionaries() -> ConnectorAccountCopy {
    copy(text)
}

/// Build the upstream-skills half of the plugin registration.
pub fn upstream_registration(config: &Config) -> UpstreamSkillsPluginRegistration {
    UpstreamSkillsPluginRegistration {
        name: NAME.into(),
        entry: entry_skill_path(),
        set: tmeet_skills(),
        skills_dir: config.skills_dir.as_deref().map(PathBuf::from),
    }
}

/// A guide handle as the plugin consumes it, including the watcher used by `apply`.
pub trait TencentMeetingUpstreamSkillsHandle: TencentMeetingGuides {
    fn directory(&self) -> &Path;
    fn watch(
        &self,
        listener: Box<dyn Fn(UpstreamSkillsState) + Send + Sync + 'static>,
    ) -> Box<dyn FnOnce() + Send + 'static>;
    fn dispose(&self);
}

/// A registered account as the plugin reads and updates it outside an operation.
pub trait TencentMeetingAccountHandle: Send + Sync {
    fn snapshot(&self) -> TencentMeetingState;
    fn publish(&self, account: TencentMeetingAccountState);
    fn refresh(&self);
    fn dispose(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// Host services and effect ownership needed for the exact `apply` composition.
pub trait TencentMeetingPluginContext {
    type Guides: TencentMeetingUpstreamSkillsHandle + Clone + Send + Sync + 'static;
    type Account: TencentMeetingAccountHandle + Send + Sync + 'static;
    type Error: fmt::Display;

    fn register_upstream_skills(
        &self,
        registration: UpstreamSkillsPluginRegistration,
    ) -> Result<Self::Guides, Self::Error>;
    fn register_cli_account(
        &self,
        registration: CliAccountPluginRegistration,
    ) -> Result<Self::Account, Self::Error>;
    /// Invoke `register` now and own the returned disposer until plugin unload.
    fn effect(
        &self,
        register: Box<dyn FnOnce() -> Box<dyn FnOnce() + Send + 'static> + Send + 'static>,
    ) -> Result<(), Self::Error>;
}

/// Failure to compose the Tencent Meeting plugin.
#[derive(Debug)]
pub enum PluginApplyError {
    Config(String),
    Directory(DirectoryError),
    Service(String),
}

impl fmt::Display for PluginApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(message) | Self::Service(message) => f.write_str(message),
            Self::Directory(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PluginApplyError {}

/// Register the entry skill and the CLI with its account, whose view follows the guide.
///
/// The generic context is the native equivalent of the two Cordis services the
/// TypeScript plugin injects. This function owns the ordering and state joining:
/// executable validation, upstream registration, initial account projection,
/// operation callback construction, and the effect that republishes the current
/// account whenever guide download state changes.
pub fn apply<C>(ctx: &C, config: &Config) -> Result<(), PluginApplyError>
where
    C: TencentMeetingPluginContext,
{
    config.validate().map_err(PluginApplyError::Config)?;
    let executable =
        resolve_cli_executable(config.bin_dir.as_deref()).map_err(PluginApplyError::Directory)?;
    let guides = ctx
        .register_upstream_skills(upstream_registration(config))
        .map_err(|error| PluginApplyError::Service(error.to_string()))?;

    let perform_guides = guides.clone();
    let perform: TencentMeetingPerform = Arc::new(move |kind, control, signal| {
        let performer = perform_with(perform_guides.clone());
        Box::pin(async move { performer.perform(kind, control, signal).await })
    });
    let account = ctx
        .register_cli_account(CliAccountPluginRegistration {
            name: NAME.into(),
            package_name: TENCENT_MEETING_PACKAGE.into(),
            cli: CliPathContext {
                product: "Tencent Meeting".into(),
                program: PROGRAM.into(),
                executable,
            },
            account: TencentMeetingAccountState::unchecked(guides.state()),
            check: TencentMeetingOperationKind::Check,
            cancellable: vec![TencentMeetingPhase::Authorizing],
            authorization_hosts: vec!["meeting.tencent.com".into()],
            perform,
            dictionaries: super::locales::DICTIONARIES,
            operations: operations_with_dictionaries(),
            copy: copy_with_dictionaries(),
            present: present_with_dictionaries,
        })
        .map_err(|error| PluginApplyError::Service(error.to_string()))?;

    let account = Arc::new(account);
    let watch_guides = guides.clone();
    ctx.effect(Box::new(move || {
        let watched_account = Arc::clone(&account);
        let unsubscribe = watch_guides.watch(Box::new(move |skills| {
            let mut next = watched_account.snapshot().account.clone();
            next.skills = skills;
            watched_account.publish(next);
        }));
        Box::new(move || unsubscribe())
    }))
    .map_err(|error| PluginApplyError::Service(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_accepts_omission_and_rejects_empty_strings() {
        Config::default().validate().unwrap();
        Config {
            bin_dir: Some("/opt/tmeet/bin".into()),
            skills_dir: Some("/opt/tmeet/skills".into()),
        }
        .validate()
        .unwrap();
        assert!(
            Config {
                bin_dir: Some(String::new()),
                skills_dir: None,
            }
            .validate()
            .is_err()
        );
        assert!(
            Config {
                bin_dir: None,
                skills_dir: Some(String::new()),
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn registration_constants_match_the_source_plugin() {
        assert_eq!(NAME, "tencent-meeting");
        assert_eq!(INJECT, ["cliAccounts", "upstreamSkills"]);
        let registration = upstream_registration(&Config::default());
        assert_eq!(registration.name, NAME);
        assert!(registration.entry.ends_with("SKILL.md"));
    }
}
