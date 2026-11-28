//! DingTalk plugin composition contract.
//!
//! The real Cordis service registry is a cross-lane surface. This module keeps
//! plugin configuration, validation, registration field values, runtime-context
//! text, and construction ordering exact while exposing narrow facades the host
//! integrator can adapt without weakening behavior.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};

use crate::units::u036a::account::{
    DingtalkAbortSignal, DingtalkOperationControl, DingtalkPerformer, perform_with,
};
use crate::units::u036a::locales;
use crate::units::u036a::presentation::{
    self, ConnectorAccountCopy, ConnectorAccountDisplay, ConnectorAccountOperation,
    DINGTALK_PACKAGE,
};
use crate::units::u036a::release::{
    DingtalkLogger, DingtalkProfile, DwsRelease, DwsReleaseError, DwsReleaseOptions,
    executable_file_name, host_executable_file_name,
};
use crate::units::u036a::types::{DingtalkAccountState, DingtalkOperationKind, DingtalkState};

/// Plugin name.
pub const NAME: &str = "dingtalk";
/// Services the CLI's account and its skill register with.
pub const INJECT: [&str; 2] = ["cliAccounts", "skills"];
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
pub const DEFAULT_RELEASE_TIMEOUT_MS: u64 = 300_000;
pub const DEFAULT_RELEASE_URLS: [&str; 2] = [
    "https://github.com/DingTalk-Real-AI/dingtalk-workspace-cli/releases/download",
    "https://gitee.com/dingtalk-real-ai/dingtalk-workspace-cli/releases/download",
];

/// Where dws and its skills come from, and how long one download may take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills_dir: Option<PathBuf>,
    #[serde(default = "default_release_urls")]
    pub release_urls: Vec<String>,
    #[serde(default = "default_release_timeout_ms")]
    pub release_timeout_ms: u64,
}

pub fn default_release_urls() -> Vec<String> {
    DEFAULT_RELEASE_URLS
        .iter()
        .map(|url| (*url).to_string())
        .collect()
}
pub const fn default_release_timeout_ms() -> u64 {
    DEFAULT_RELEASE_TIMEOUT_MS
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bin_dir: None,
            skills_dir: None,
            release_urls: default_release_urls(),
            release_timeout_ms: DEFAULT_RELEASE_TIMEOUT_MS,
        }
    }
}

/// Refuse a download prefix that the pattern admits but that does not parse as
/// a URL, such as `https://[`.
pub fn parsed_url(value: &str) -> Result<String, String> {
    url::Url::parse(value).map_err(|_| format!("releaseUrls: {value} is not a URL"))?;
    Ok(value.to_string())
}

fn valid_release_prefix(value: &str) -> bool {
    value.starts_with("https://")
        && !value
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '#' | '@'))
        && parsed_url(value).is_ok()
}

impl Config {
    /// Apply the TypeScript `Config` schema's semantic validation. Serde fills
    /// the two defaults; this validation rejects non-HTTPS or non-URL prefixes,
    /// empty lists/directories, fractional JSON numbers (represented before
    /// deserialization), zero, and values above the JavaScript timer clamp.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(bin_dir) = &self.bin_dir {
            if bin_dir.as_os_str().is_empty() {
                return Err("binDir: must be non-empty".into());
            }
        }
        if let Some(skills_dir) = &self.skills_dir {
            if skills_dir.as_os_str().is_empty() {
                return Err("skillsDir: must be non-empty".into());
            }
        }
        if self.release_urls.is_empty() {
            return Err("releaseUrls: must contain at least one URL".into());
        }
        for value in &self.release_urls {
            if !valid_release_prefix(value) {
                return Err(format!("releaseUrls: {value} is not an HTTPS URL prefix"));
            }
        }
        if self.release_timeout_ms == 0 || self.release_timeout_ms > MAX_TIMER_DELAY_MS {
            return Err(format!(
                "releaseTimeoutMs: must be a positive integer no greater than {MAX_TIMER_DELAY_MS}"
            ));
        }
        Ok(())
    }

    fn release_options(&self, profile: Option<DingtalkProfile>) -> DwsReleaseOptions {
        DwsReleaseOptions {
            bin_dir: self.bin_dir.clone(),
            skills_dir: self.skills_dir.clone(),
            release_urls: self.release_urls.clone(),
            release_timeout_ms: self.release_timeout_ms,
            profile,
        }
    }
}

/// What one app plugin states about its CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliPathContext {
    pub product: String,
    pub program: String,
    pub executable: PathBuf,
    pub scripts: bool,
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| format!("\"{}\"", text.replace('"', "\\\"")))
}

fn pwsh_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn posix_dirname(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let trimmed = text.trim_end_matches('/');
    let Some(index) = trimmed.rfind('/') else {
        return ".".into();
    };
    if index == 0 {
        "/".into()
    } else {
        trimmed[..index].to_string()
    }
}

fn windows_dirname(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    let trimmed = text.trim_end_matches(['/', '\\']);
    let separator = trimmed.rfind(['/', '\\']);
    let Some(index) = separator else {
        return ".".into();
    };
    if index == 0 {
        return trimmed[..1].to_string();
    }
    // `C:\x` and `C:/x` keep the separator only when removing it would leave
    // the drive root, matching Node's win32.dirname form closely.
    if index == 2 && trimmed.as_bytes().get(1) == Some(&b':') {
        return trimmed[..=index].to_string();
    }
    trimmed[..index].to_string()
}

/// Runtime-context text in the shell dialect of the host platform. Paths are
/// shell literals, so their exact characters survive unchanged.
pub fn cli_path_context_text(cli: &CliPathContext, platform: &str) -> String {
    let product = &cli.product;
    let program = &cli.program;
    let executable = cli.executable.to_string_lossy().into_owned();
    if platform == "win32" {
        let mut lines = vec![format!(
            "{product} CLI: run `{program}` by its absolute path with the call operator, & {}; the bare name may resolve to another installation or to none.",
            pwsh_literal(&executable)
        )];
        if cli.scripts {
            lines.push(format!(
                "Scripts in the {product} skill call `{program}` by name; start only the commands that run them with $env:PATH = {} + $env:PATH, and never run `{program}` by name yourself.",
                pwsh_literal(&format!("{};", windows_dirname(&cli.executable)))
            ));
        }
        return lines.join("\n");
    }
    let mut lines = vec![format!(
        "{product} CLI: run `{program}` by its absolute path {}; the bare name may resolve to another installation or to none.",
        json_string(&executable)
    )];
    if cli.scripts {
        lines.push(format!(
            "Scripts in the {product} skill call `{program}` by name; prefix only the commands that run them with PATH={}, and never export PATH or run `{program}` by name yourself.",
            json_string(&format!("{}:$PATH", posix_dirname(&cli.executable)))
        ));
    }
    lines.join("\n")
}

/// CLI-account registration values exactly as `apply` computes them. Behavior
/// callbacks stay in `account::DingtalkPerformer` and `release::DwsRelease`;
/// this value is the inspectable, transport-safe part of the registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DingtalkRegistrationSpec {
    pub name: &'static str,
    pub package_name: &'static str,
    pub cli: CliPathContext,
    pub check: &'static str,
    pub cancellable: [&'static str; 2],
    pub authorization_hosts: [&'static str; 1],
    pub context_name: &'static str,
    pub provider_name: &'static str,
    pub include_default_roots: bool,
    pub watch: bool,
}

/// The constructed plugin plan: release installation, CLI registration values,
/// filesystem-skill provider configuration, and the runtime-context text. The
/// host integration owns Cordis effect disposal and starts `account.refresh()`.
pub struct DingtalkApplyPlan {
    pub release: DwsRelease,
    pub registration: DingtalkRegistrationSpec,
    pub runtime_context: String,
}

/// Construct the exact registration values and release. This performs no hidden
/// fallback: invalid config and an unusable configured installation fail at load.
pub fn apply_plan(
    config: &Config,
    profile: Option<DingtalkProfile>,
    logger: Arc<dyn DingtalkLogger>,
    platform: &str,
) -> Result<DingtalkApplyPlan, DwsReleaseError> {
    config.validate().map_err(|message| DwsReleaseError {
        message,
        cause: None,
    })?;
    let release = DwsRelease::new(config.release_options(profile), logger)?;
    let executable = release.directory.join(host_executable_file_name());
    let cli = CliPathContext {
        product: "DingTalk".into(),
        program: "dws".into(),
        executable,
        scripts: true,
    };
    let runtime_context = cli_path_context_text(&cli, platform);
    Ok(DingtalkApplyPlan {
        release,
        registration: DingtalkRegistrationSpec {
            name: NAME,
            package_name: DINGTALK_PACKAGE,
            cli,
            check: "check",
            cancellable: ["downloading", "authorizing"],
            authorization_hosts: ["login.dingtalk.com"],
            context_name: "dingtalk:cli",
            provider_name: "dingtalk",
            include_default_roots: false,
            watch: true,
        },
        runtime_context,
    })
}

/// Compute the executable path registered for one release directory and platform.
pub fn executable_for_platform(directory: &Path, platform: &str) -> PathBuf {
    directory.join(executable_file_name(platform))
}

/// Object-safe performer port handed across the CLI-account service boundary.
#[async_trait]
pub trait DingtalkAccountPerform: Send + Sync {
    async fn perform(
        &self,
        kind: DingtalkOperationKind,
        control: &dyn DingtalkOperationControl,
        signal: &dyn DingtalkAbortSignal,
    ) -> Result<(), crate::units::u036a::account::DingtalkOperationError>;
}

/// The performer produced by `performWith` for one concrete release.
pub struct DwsAccountPerformer {
    inner: DingtalkPerformer<crate::units::u036a::release::DwsRelease>,
}

impl DwsAccountPerformer {
    pub fn new(release: Arc<crate::units::u036a::release::DwsRelease>) -> Self {
        Self {
            inner: perform_with(release),
        }
    }
}

#[async_trait]
impl DingtalkAccountPerform for DwsAccountPerformer {
    async fn perform(
        &self,
        kind: DingtalkOperationKind,
        control: &dyn DingtalkOperationControl,
        signal: &dyn DingtalkAbortSignal,
    ) -> Result<(), crate::units::u036a::account::DingtalkOperationError> {
        self.inner.perform(kind, control, signal).await
    }
}

/// Registration input mirroring the object passed to `ctx.cliAccounts.register`.
/// Behavior remains typed: `perform` is the account operation implementation and
/// `present` is the pure presenter function pointer.
pub struct DingtalkCliAccountRegistrationInput {
    pub spec: DingtalkRegistrationSpec,
    pub release: Arc<crate::units::u036a::release::DwsRelease>,
    pub initial_account: DingtalkAccountState,
    pub perform: Arc<dyn DingtalkAccountPerform>,
    pub dictionaries:
        std::collections::BTreeMap<&'static str, &'static [(&'static str, &'static str)]>,
    pub operations: Vec<ConnectorAccountOperation>,
    pub copy: ConnectorAccountCopy,
    pub present: fn(&DingtalkState) -> ConnectorAccountDisplay,
}

/// Registration handle the CLI-account service returns. `refresh` starts the
/// initial check without waiting for it, exactly as the TypeScript Service does.
pub trait DingtalkAccountRegistration: Send {
    fn refresh(&self);
}

/// Disposable host effect facade. Implementations own their Cordis disposal
/// semantics; this trait merely gives the plugin boundary a concrete object.
pub trait DingtalkEffect: Send {
    fn dispose(self: Box<Self>);
}

/// Filesystem skill-provider configuration exactly matching the child plugin
/// options used by the DingTalk package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DingtalkSkillFilesystemConfig {
    pub provider_name: &'static str,
    pub include_default_roots: bool,
    pub watch: bool,
    pub bundled_skill_dir: PathBuf,
}

/// Host ports needed by `apply`. They are deliberately narrow facades around
/// cross-lane Cordis services; no DingTalk behavior is delegated through them.
pub trait DingtalkPluginPorts {
    fn register_cli_account(
        &self,
        registration: DingtalkCliAccountRegistrationInput,
    ) -> Box<dyn DingtalkAccountRegistration>;
    fn register_filesystem_skills(
        &self,
        config: DingtalkSkillFilesystemConfig,
    ) -> Box<dyn DingtalkEffect>;
}

/// Live plugin effects, returned so tests and hosts can exercise refresh and
/// disposal without a hidden singleton.
pub struct DingtalkPluginEffects {
    pub account: Box<dyn DingtalkAccountRegistration>,
    pub skills: Box<dyn DingtalkEffect>,
}

/// Register dws with its account, register its watched filesystem skill root,
/// start the load-time account refresh, and start pruning replaced releases.
/// Invalid configuration and unusable configured locations fail before any
/// registration, matching the TypeScript plugin's loud load-time failure.
pub fn apply(
    ports: &dyn DingtalkPluginPorts,
    config: &Config,
    profile: Option<DingtalkProfile>,
    logger: Arc<dyn DingtalkLogger>,
) -> Result<DingtalkPluginEffects, DwsReleaseError> {
    config.validate().map_err(|message| DwsReleaseError {
        message,
        cause: None,
    })?;
    let release = Arc::new(crate::units::u036a::release::DwsRelease::new(
        config.release_options(profile),
        logger,
    )?);
    let executable = release.directory.join(host_executable_file_name());
    let cli = CliPathContext {
        product: "DingTalk".into(),
        program: "dws".into(),
        executable,
        scripts: true,
    };
    let spec = DingtalkRegistrationSpec {
        name: NAME,
        package_name: DINGTALK_PACKAGE,
        cli,
        check: "check",
        cancellable: ["downloading", "authorizing"],
        authorization_hosts: ["login.dingtalk.com"],
        context_name: "dingtalk:cli",
        provider_name: "dingtalk",
        include_default_roots: false,
        watch: true,
    };
    let skill_config = DingtalkSkillFilesystemConfig {
        provider_name: "dingtalk",
        include_default_roots: false,
        watch: true,
        bundled_skill_dir: release.skill_root.clone(),
    };
    let account = ports.register_cli_account(DingtalkCliAccountRegistrationInput {
        spec,
        release: Arc::clone(&release),
        initial_account: DingtalkAccountState::Unchecked,
        perform: Arc::new(DwsAccountPerformer::new(Arc::clone(&release))),
        dictionaries: locales::dictionaries(),
        operations: presentation::operations(),
        copy: presentation::copy(),
        present: presentation::present_account,
    });
    let skills = ports.register_filesystem_skills(skill_config);
    account.refresh();
    release.prune_in_background();
    Ok(DingtalkPluginEffects { account, skills })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_match_the_schema() {
        let config = Config::default();
        assert_eq!(config.release_urls, default_release_urls());
        assert_eq!(config.release_timeout_ms, 300_000);
        config.validate().unwrap();
    }

    #[test]
    fn rejects_invalid_release_sources_and_limits() {
        for url in [
            "http://releases.example/download",
            "https://releases.example/?a=1",
            "https://releases.example/#a",
            "https://user@releases.example",
            "https://releases.example:bad",
            "https://[",
            "https://:",
        ] {
            let config = Config {
                release_urls: vec![url.into()],
                ..Config::default()
            };
            assert!(config.validate().is_err(), "{url}");
        }
        let empty = Config {
            release_urls: vec![],
            ..Config::default()
        };
        assert!(empty.validate().is_err());
        let zero = Config {
            release_timeout_ms: 0,
            ..Config::default()
        };
        assert!(zero.validate().is_err());
    }

    #[test]
    fn runtime_context_quotes_posix_path_exactly() {
        let text = cli_path_context_text(
            &CliPathContext {
                product: "DingTalk".into(),
                program: "dws".into(),
                executable: PathBuf::from("/tmp/a b/dws"),
                scripts: true,
            },
            "darwin",
        );
        assert_eq!(
            text,
            "DingTalk CLI: run `dws` by its absolute path \"/tmp/a b/dws\"; the bare name may resolve to another installation or to none.\nScripts in the DingTalk skill call `dws` by name; prefix only the commands that run them with PATH=\"/tmp/a b:$PATH\", and never export PATH or run `dws` by name yourself."
        );
    }

    struct TestEffect;
    impl DingtalkEffect for TestEffect {
        fn dispose(self: Box<Self>) {}
    }

    struct TestAccountHandle {
        refreshed: std::sync::Mutex<bool>,
    }
    impl DingtalkAccountRegistration for TestAccountHandle {
        fn refresh(&self) {
            *self.refreshed.lock().unwrap() = true;
        }
    }

    #[derive(Default)]
    struct PortState {
        registration: Option<(String, PathBuf, bool, usize, usize)>,
        skill_config: Option<DingtalkSkillFilesystemConfig>,
        refreshed: bool,
    }

    struct TestPorts {
        state: std::sync::Mutex<PortState>,
    }

    impl DingtalkPluginPorts for TestPorts {
        fn register_cli_account(
            &self,
            registration: DingtalkCliAccountRegistrationInput,
        ) -> Box<dyn DingtalkAccountRegistration> {
            let mut state = self.state.lock().unwrap();
            state.registration = Some((
                registration.spec.name.to_string(),
                registration.spec.cli.executable.clone(),
                registration.initial_account == DingtalkAccountState::Unchecked,
                registration.dictionaries.len(),
                registration.operations.len(),
            ));
            state.refreshed = false;
            Box::new(TestAccountHandle {
                refreshed: std::sync::Mutex::new(false),
            })
        }
        fn register_filesystem_skills(
            &self,
            config: DingtalkSkillFilesystemConfig,
        ) -> Box<dyn DingtalkEffect> {
            self.state.lock().unwrap().skill_config = Some(config);
            Box::new(TestEffect)
        }
    }

    #[cfg(unix)]
    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, "#!/bin/sh\n").unwrap();
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    #[test]
    fn apply_registers_account_skill_and_starts_refresh() {
        let root = std::env::temp_dir().join(format!(
            "dsh-dingtalk-plugin-test-{}",
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        let bin = root.join("bin");
        let skills = root.join("skills");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(skills.join("dingtalk-shared")).unwrap();
        make_executable(&bin.join(host_executable_file_name()));
        let config = Config {
            bin_dir: Some(bin.clone()),
            skills_dir: Some(skills),
            ..Config::default()
        };
        let ports = TestPorts {
            state: std::sync::Mutex::new(PortState::default()),
        };
        let effects = apply(
            &ports,
            &config,
            Some(DingtalkProfile {
                home: root.join("home"),
                name: "web".into(),
            }),
            Arc::new(crate::units::u036a::release::NoopLogger),
        )
        .unwrap();
        effects.account.refresh();
        let state = ports.state.lock().unwrap();
        let (name, executable, unchecked, dictionaries, operations) =
            state.registration.as_ref().unwrap();
        assert_eq!(name, "dingtalk");
        assert_eq!(executable, &bin.join(host_executable_file_name()));
        assert!(unchecked);
        assert_eq!(*dictionaries, 8);
        assert_eq!(*operations, 3);
        let skill = state.skill_config.as_ref().unwrap();
        assert_eq!(skill.provider_name, "dingtalk");
        assert!(!skill.include_default_roots);
        assert!(skill.watch);
        assert!(
            skill
                .bundled_skill_dir
                .starts_with(root.join("home/cache/dingtalk/web"))
        );
        drop(state);
        let _ = std::fs::remove_dir_all(root);
    }
}
