//! WeCom plugin registration contract.
//!
//! The TypeScript plugin receives Cordis services (`upstreamSkills` and
//! `cliAccounts`) from its host. The native implementation keeps that seam
//! explicit: services supply the same narrow traits, while this module owns the
//! exact registration payload and the guide-state watcher behavior.

use crate::units::u033a::account::{
    CancellationToken, WecomError, WecomOperationControl, WecomPerformer,
};
use crate::units::u033a::directory::{self, DirectoryError};
use crate::units::u033a::locales::text;
use crate::units::u033a::presentation::{
    self, ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountOperation, WECOM_PACKAGE,
};
use crate::units::u033a::skills::{UpstreamSkillSet, entry_path, wecom_skills};
use crate::units::u033a::types::{
    UpstreamSkillsState, WecomAccountState, WecomOperationKind, WecomPhase, WecomState,
};
use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

/// Plugin name.
pub const NAME: &str = "wecom";

/// Services the CLI's authorization and the entry skill register with.
pub const INJECT: &[&str] = &["cliAccounts", "upstreamSkills"];

/// Where wecom-cli and the upstream guides are.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Absolute directory holding the `wecom-cli` executable; defaults to the
    /// installed platform package of `@wecom/cli`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin_dir: Option<PathBuf>,
    /// Absolute directory holding the upstream guides at their repository
    /// paths; when set, nothing is downloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<PathBuf>,
}

impl Config {
    /// Validate and return the configuration, matching the exported schema's
    /// accept-or-throw behavior.
    pub fn validated(self) -> Result<Self, ConfigError> {
        self.validate()?;
        Ok(self)
    }

    /// Validate the schema contract: both directories are optional but never empty.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self
            .bin_dir
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(ConfigError::new("binDir must not be empty"));
        }
        if self
            .skills_dir
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err(ConfigError::new("skillsDir must not be empty"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    message: String,
}
impl ConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ConfigError {}

/// One plugin's packaged entry skill and the upstream files it indexes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamSkillsRegistration {
    /// The skill provider's name.
    pub name: String,
    /// Absolute path of the packaged entry `SKILL.md`.
    pub entry: PathBuf,
    /// The pinned upstream files.
    pub set: UpstreamSkillSet,
    /// The configured directory holding the kept files at their repository paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<PathBuf>,
}

/// The upstream skills handle the plugin observes and retries.
pub trait UpstreamSkillsHandleLike: Send + Sync {
    fn state(&self) -> UpstreamSkillsState;
    fn retry(&self);
    /// Call a listener each time a download starts and each time it settles.
    /// The returned function withdraws the listener.
    fn watch(
        &self,
        listener: Box<dyn Fn(UpstreamSkillsState) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;
}

impl<T: UpstreamSkillsHandleLike> crate::units::u033a::account::WecomGuides for T {
    fn state(&self) -> UpstreamSkillsState {
        UpstreamSkillsHandleLike::state(self)
    }

    fn retry(&self) {
        UpstreamSkillsHandleLike::retry(self)
    }
}

/// The service that registers upstream guides.
pub trait UpstreamSkillsServiceLike {
    type Handle: UpstreamSkillsHandleLike + Clone + 'static;
    type Error: fmt::Display;

    fn register(
        &self,
        registration: UpstreamSkillsRegistration,
    ) -> Result<Self::Handle, Self::Error>;
}

/// Performer object passed to the CLI-account service.
#[async_trait]
pub trait WecomPerform: Send + Sync {
    async fn perform(
        &self,
        kind: WecomOperationKind,
        control: &(dyn WecomOperationControl + Send + Sync),
        signal: &CancellationToken,
    ) -> Result<(), WecomError>;
}

#[async_trait]
impl<G> WecomPerform for WecomPerformer<G>
where
    G: UpstreamSkillsHandleLike,
{
    async fn perform(
        &self,
        kind: WecomOperationKind,
        control: &(dyn WecomOperationControl + Send + Sync),
        signal: &CancellationToken,
    ) -> Result<(), WecomError> {
        WecomPerformer::perform(self, kind, control, signal).await
    }
}

/// The CLI path the model reads in runtime context and operations run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliPathContext {
    pub product: String,
    pub program: String,
    pub executable: PathBuf,
    pub scripts: bool,
}

/// The exact WeCom CLI-account registration payload. Generic `P` is the
/// operation performer, usually `WecomPerformer` over the service's guides handle.
#[derive(Clone, Debug)]
pub struct WecomCliAccountRegistration<P> {
    pub name: &'static str,
    pub package_name: &'static str,
    pub cli: CliPathContext,
    pub account: WecomAccountState,
    pub check: WecomOperationKind,
    pub cancellable: Vec<WecomPhase>,
    pub authorization_hosts: Vec<&'static str>,
    pub perform: P,
}

impl<P> WecomCliAccountRegistration<P> {
    /// Operations exposed as Plugins-page actions.
    pub fn operations(&self) -> Vec<ConnectorAccountOperation> {
        presentation::operations(&text)
    }

    /// Fixed section copy.
    pub fn copy(&self) -> ConnectorAccountCopy {
        presentation::copy(&text)
    }

    /// Map one credential-free view to the section display.
    pub fn present(&self, view: &WecomState) -> ConnectorAccountDisplay {
        presentation::present_account(view, &text)
    }
}

/// A registered WeCom account handle as the plugin itself uses it.
pub trait CliAccountHandleLike: Send + Sync {
    fn snapshot(&self) -> WecomState;
    fn publish(&self, account: WecomAccountState);
}

/// The service that registers CLI accounts.
pub trait CliAccountsServiceLike {
    type Handle: CliAccountHandleLike + Clone + 'static;
    type Error: fmt::Display;

    fn register_wecom<P>(
        &self,
        registration: WecomCliAccountRegistration<P>,
    ) -> Result<Self::Handle, Self::Error>;
}

/// Error raised while applying the plugin.
#[derive(Debug)]
pub enum WecomPluginError {
    Config(ConfigError),
    Directory(DirectoryError),
    UpstreamSkills(String),
    CliAccounts(String),
}

impl fmt::Display for WecomPluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => error.fmt(f),
            Self::Directory(error) => error.fmt(f),
            Self::UpstreamSkills(error) | Self::CliAccounts(error) => f.write_str(error),
        }
    }
}
impl std::error::Error for WecomPluginError {}

/// Owning guard for the `guides.watch` effect. Dropping it withdraws the listener,
/// matching Cordis effect disposal.
pub struct WatchEffect {
    dispose: Option<Box<dyn FnOnce() + Send>>,
}

impl WatchEffect {
    pub fn new(dispose: Box<dyn FnOnce() + Send>) -> Self {
        Self {
            dispose: Some(dispose),
        }
    }

    pub fn dispose(mut self) {
        if let Some(dispose) = self.dispose.take() {
            dispose();
        }
    }
}

impl Drop for WatchEffect {
    fn drop(&mut self) {
        if let Some(dispose) = self.dispose.take() {
            dispose();
        }
    }
}

/// The active plugin registration returned to the host integration layer.
pub struct AppliedWecom<G, A> {
    pub executable: PathBuf,
    pub guides: G,
    pub account: A,
    pub guides_watch: WatchEffect,
}

/// Build the exact upstream registration for one package root.
pub fn upstream_registration(config: &Config, package_root: &Path) -> UpstreamSkillsRegistration {
    UpstreamSkillsRegistration {
        name: NAME.to_owned(),
        entry: entry_path(package_root),
        set: wecom_skills(),
        skills_dir: config.skills_dir.clone(),
    }
}

/// Build the exact CLI-account registration for the resolved executable and guides.
pub fn account_registration<P>(
    executable: PathBuf,
    account: WecomAccountState,
    perform: P,
) -> WecomCliAccountRegistration<P> {
    WecomCliAccountRegistration {
        name: NAME,
        package_name: WECOM_PACKAGE,
        cli: CliPathContext {
            product: "WeCom".to_owned(),
            program: directory::PROGRAM.to_owned(),
            executable,
            scripts: true,
        },
        account,
        check: WecomOperationKind::Check,
        cancellable: vec![WecomPhase::Authorizing],
        authorization_hosts: vec!["work.weixin.qq.com"],
        perform,
    }
}

/// Register the entry skill and the CLI with its authorization, whose view
/// follows the guides' download.
///
/// Resolution and registration order intentionally match TypeScript `apply`:
/// validate configuration, fail early when `wecom-cli` is not executable,
/// register guides, register the account, then install the guide-state watcher.
pub fn apply<U, A>(
    upstream_skills: &U,
    cli_accounts: &A,
    config: &Config,
    package_root: &Path,
) -> Result<AppliedWecom<U::Handle, A::Handle>, WecomPluginError>
where
    U: UpstreamSkillsServiceLike,
    A: CliAccountsServiceLike,
{
    config.validate().map_err(WecomPluginError::Config)?;
    let executable = directory::resolve_cli_executable(config.bin_dir.as_deref())
        .map_err(WecomPluginError::Directory)?;
    let guides = upstream_skills
        .register(upstream_registration(config, package_root))
        .map_err(|error| WecomPluginError::UpstreamSkills(error.to_string()))?;
    let performer = WecomPerformer::new(guides.clone());
    let initial = WecomAccountState {
        state: crate::units::u033a::types::WecomAuthorizationState::Unchecked,
        bot_id: None,
        skills: guides.state(),
    };
    let registration = account_registration(executable.clone(), initial, performer);
    let account = cli_accounts
        .register_wecom(registration)
        .map_err(|error| WecomPluginError::CliAccounts(error.to_string()))?;
    let watched_account = account.clone();
    let watcher = guides.watch(Box::new(move |skills| {
        let mut next = watched_account.snapshot().account;
        next.skills = skills;
        watched_account.publish(next);
    }));
    Ok(AppliedWecom {
        executable,
        guides,
        account,
        guides_watch: WatchEffect::new(watcher),
    })
}

/// Explicitly named form retained for integration code that wants to emphasize
/// the service-injection boundary.
pub fn apply_with_services<U, A>(
    upstream_skills: &U,
    cli_accounts: &A,
    config: &Config,
    package_root: &Path,
) -> Result<AppliedWecom<U::Handle, A::Handle>, WecomPluginError>
where
    U: UpstreamSkillsServiceLike,
    A: CliAccountsServiceLike,
{
    apply(upstream_skills, cli_accounts, config, package_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u033a::types::WecomAuthorizationState;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let id = NEXT.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir()
                .join(format!("dsh-wecom-plugin-test-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp");
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Clone)]
    struct GuidesHandle {
        state: Arc<Mutex<UpstreamSkillsState>>,
        listeners: Arc<Mutex<Vec<Box<dyn Fn(UpstreamSkillsState) + Send + Sync>>>>,
    }
    impl Default for GuidesHandle {
        fn default() -> Self {
            Self {
                state: Arc::new(Mutex::new(UpstreamSkillsState::Failed)),
                listeners: Arc::new(Mutex::new(Vec::new())),
            }
        }
    }
    impl UpstreamSkillsHandleLike for GuidesHandle {
        fn state(&self) -> UpstreamSkillsState {
            *self.state.lock().expect("state poisoned")
        }
        fn retry(&self) {}
        fn watch(
            &self,
            listener: Box<dyn Fn(UpstreamSkillsState) + Send + Sync>,
        ) -> Box<dyn FnOnce() + Send> {
            self.listeners
                .lock()
                .expect("listeners poisoned")
                .push(listener);
            Box::new(|| {})
        }
    }
    struct Upstream {
        handle: GuidesHandle,
        registrations: Mutex<Vec<UpstreamSkillsRegistration>>,
    }
    impl UpstreamSkillsServiceLike for Upstream {
        type Handle = GuidesHandle;
        type Error = fmt::Error;
        fn register(
            &self,
            registration: UpstreamSkillsRegistration,
        ) -> Result<Self::Handle, Self::Error> {
            self.registrations
                .lock()
                .expect("registrations poisoned")
                .push(registration);
            Ok(self.handle.clone())
        }
    }

    #[derive(Clone)]
    struct AccountHandle {
        state: Arc<Mutex<WecomState>>,
    }
    impl Default for AccountHandle {
        fn default() -> Self {
            Self {
                state: Arc::new(Mutex::new(WecomState::new(WecomAccountState::unchecked(
                    UpstreamSkillsState::Failed,
                )))),
            }
        }
    }
    impl CliAccountHandleLike for AccountHandle {
        fn snapshot(&self) -> WecomState {
            self.state.lock().expect("state poisoned").clone()
        }
        fn publish(&self, account: WecomAccountState) {
            self.state.lock().expect("state poisoned").account = account;
        }
    }
    struct Accounts {
        handle: AccountHandle,
    }
    impl CliAccountsServiceLike for Accounts {
        type Handle = AccountHandle;
        type Error = fmt::Error;
        fn register_wecom<P>(
            &self,
            registration: WecomCliAccountRegistration<P>,
        ) -> Result<Self::Handle, Self::Error> {
            self.handle.publish(registration.account);
            assert_eq!(registration.authorization_hosts, ["work.weixin.qq.com"]);
            assert_eq!(registration.cancellable, [WecomPhase::Authorizing]);
            assert!(registration.cli.scripts);
            Ok(self.handle.clone())
        }
    }

    #[test]
    fn config_accepts_absent_directories_and_rejects_empty_ones() {
        Config::default().validate().expect("empty config");
        Config {
            bin_dir: Some(PathBuf::new()),
            skills_dir: None,
        }
        .validate()
        .expect_err("empty binDir");
        Config {
            bin_dir: None,
            skills_dir: Some(PathBuf::new()),
        }
        .validate()
        .expect_err("empty skillsDir");
    }

    #[test]
    fn apply_registers_in_order_and_watches_guide_state() {
        let temp = TempDir::new();
        let executable = temp
            .0
            .join(directory::executable_file_name(directory::node_platform()));
        fs::write(&executable, "").expect("write executable");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&executable).expect("metadata").permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&executable, permissions).expect("chmod");
        }
        let upstream = Upstream {
            handle: GuidesHandle::default(),
            registrations: Mutex::new(Vec::new()),
        };
        *upstream.handle.state.lock().expect("state poisoned") = UpstreamSkillsState::Installed;
        let accounts = Accounts {
            handle: AccountHandle::default(),
        };
        let config = Config {
            bin_dir: Some(temp.0.clone()),
            skills_dir: Some(PathBuf::from("/guides")),
        };
        let applied = apply_with_services(&upstream, &accounts, &config, Path::new("/plugin"))
            .expect("apply");
        assert_eq!(applied.executable, executable);
        assert_eq!(
            applied.account.snapshot().account.state,
            WecomAuthorizationState::Unchecked
        );
        assert_eq!(
            applied.account.snapshot().account.skills,
            UpstreamSkillsState::Installed
        );
        let registrations = upstream
            .registrations
            .lock()
            .expect("registrations poisoned");
        assert_eq!(registrations.len(), 1);
        assert_eq!(
            registrations[0].entry,
            Path::new("/plugin/skills/wecom/SKILL.md")
        );
        assert_eq!(registrations[0].skills_dir, Some(PathBuf::from("/guides")));
        drop(registrations);

        *upstream.handle.state.lock().expect("state poisoned") = UpstreamSkillsState::Failed;
        for listener in upstream
            .handle
            .listeners
            .lock()
            .expect("listeners poisoned")
            .iter()
        {
            listener(UpstreamSkillsState::Failed);
        }
        assert_eq!(
            applied.account.snapshot().account.skills,
            UpstreamSkillsState::Failed
        );
    }
}
