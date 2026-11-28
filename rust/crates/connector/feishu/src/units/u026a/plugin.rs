//! Feishu plugin registration metadata and the narrow host seam the native
//! Cordis integration implements.

use super::FeishuError;
use super::account::{self, AbortSignal, FeishuOperationControl};
use super::cli::{PROGRAM, resolve_cli_executable};
use super::locales::{self, LANGUAGES};
use super::presentation::{self, ConnectorAccountCopy, ConnectorAccountOperation, FEISHU_PACKAGE};
use super::skills::FeishuSkillProvider;
use super::types::{FeishuAccountState, FeishuOperationKind, FeishuPhase};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

/// Plugin name.
pub const NAME: &str = "feishu";

/// Services the CLI's account and its skill register with.
pub const INJECT: &[&str] = &["cliAccounts", "skills"];

/// Authorization hosts whose HTTPS links, and their subdomains' links, may reach the page.
pub const AUTHORIZATION_HOSTS: &[&str] = &["feishu.cn", "larksuite.com"];

/// Phases in which the Plugins page can cancel an operation.
pub const CANCELLABLE: &[FeishuPhase] = &[FeishuPhase::Configuring, FeishuPhase::Authorizing];

/// Where lark-cli is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Absolute directory holding the `lark-cli` executable; defaults to the
    /// installed `@larksuite/cli` package.
    #[serde(rename = "binDir", skip_serializing_if = "Option::is_none")]
    pub bin_dir: Option<String>,
}

impl Config {
    /// Validate the TypeScript plugin config schema: `binDir` may be omitted but
    /// is never empty.
    pub fn validate(&self) -> Result<(), FeishuError> {
        if self.bin_dir.as_deref().is_some_and(str::is_empty) {
            return Err(FeishuError::new("feishu: binDir must be non-empty"));
        }
        Ok(())
    }
}

/// CLI identity and executable the runtime context publishes to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliPathContext {
    pub product: &'static str,
    pub program: &'static str,
    pub executable: PathBuf,
}

/// Boxed form of [`account::perform`] suitable for registration storage.
pub type PerformFn =
    for<'a> fn(
        FeishuOperationKind,
        &'a dyn FeishuOperationControl,
        &'a AbortSignal,
    ) -> Pin<Box<dyn Future<Output = Result<(), FeishuError>> + Send + 'a>>;

fn perform_boxed<'a>(
    kind: FeishuOperationKind,
    control: &'a dyn FeishuOperationControl,
    signal: &'a AbortSignal,
) -> Pin<Box<dyn Future<Output = Result<(), FeishuError>> + Send + 'a>> {
    Box::pin(account::perform(kind, control, signal))
}

/// Everything the CLI-account service needs for the Feishu registration except
/// the service-owned runtime machinery itself.
pub struct FeishuPluginSpec {
    pub name: &'static str,
    pub package_name: &'static str,
    pub cli: CliPathContext,
    pub account: FeishuAccountState,
    pub check: FeishuOperationKind,
    pub cancellable: &'static [FeishuPhase],
    pub authorization_hosts: &'static [&'static str],
    pub perform: PerformFn,
    pub dictionaries: &'static [(&'static str, &'static [(&'static str, &'static str)])],
    pub operations: Vec<ConnectorAccountOperation>,
    pub copy: ConnectorAccountCopy,
}

/// Build the exact registration values `apply` supplies in the TypeScript plugin.
pub fn plugin_spec(config: &Config) -> Result<FeishuPluginSpec, FeishuError> {
    config.validate()?;
    let executable = resolve_cli_executable(config.bin_dir.as_deref().map(std::path::Path::new))?;
    Ok(FeishuPluginSpec {
        name: NAME,
        package_name: FEISHU_PACKAGE,
        cli: CliPathContext {
            product: "Feishu",
            program: PROGRAM,
            executable,
        },
        account: FeishuAccountState::Unchecked,
        check: FeishuOperationKind::Check,
        cancellable: CANCELLABLE,
        authorization_hosts: AUTHORIZATION_HOSTS,
        perform: perform_boxed,
        dictionaries: LANGUAGES,
        operations: presentation::operations(&locales::text),
        copy: presentation::copy(&locales::text),
    })
}

/// Narrow cross-lane host registration seam. A Cordis adapter implements these
/// two calls with `ctx.cliAccounts.register` and `ctx.skills.registerProvider`;
/// operation execution, Plugins-page observation, withdrawal ordering, and
/// provider disposal belong to those services, not to this plugin.
pub trait FeishuPluginHost {
    fn register_cli_account(&self, spec: FeishuPluginSpec) -> Result<(), FeishuError>;
    fn register_skill_provider(&self, provider: FeishuSkillProvider) -> Result<(), FeishuError>;
}

/// Register the CLI with its account, and the skill, in the same order as the
/// TypeScript plugin.
pub fn apply(host: &impl FeishuPluginHost, config: &Config) -> Result<(), FeishuError> {
    let spec = plugin_spec(config)?;
    host.register_cli_account(spec)?;
    host.register_skill_provider(FeishuSkillProvider::packaged()?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir_all, set_permissions, write};

    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn bin_dir() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "dsh-feishu-plugin-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        create_dir_all(&root).unwrap();
        let file = root.join(super::super::cli::executable_file_name(if cfg!(windows) {
            "win32"
        } else {
            std::env::consts::OS
        }));
        write(&file, b"").unwrap();
        #[cfg(unix)]
        set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        root
    }

    #[test]
    fn config_takes_optional_never_empty_bin_dir() {
        Config::default().validate().unwrap();
        Config {
            bin_dir: Some("/opt/lark/bin".into()),
        }
        .validate()
        .unwrap();
        assert!(
            Config {
                bin_dir: Some(String::new())
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn plugin_spec_matches_the_typescript_registration() {
        let bin = bin_dir();
        let spec = plugin_spec(&Config {
            bin_dir: Some(bin.to_string_lossy().into_owned()),
        })
        .unwrap();
        assert_eq!(spec.name, "feishu");
        assert_eq!(spec.package_name, FEISHU_PACKAGE);
        assert_eq!(spec.cli.product, "Feishu");
        assert_eq!(spec.cli.program, "lark-cli");
        assert!(spec.cli.executable.ends_with(if cfg!(windows) {
            "lark-cli.exe"
        } else {
            "lark-cli"
        }));
        assert_eq!(spec.account, FeishuAccountState::Unchecked);
        assert_eq!(spec.check, FeishuOperationKind::Check);
        assert_eq!(spec.cancellable, CANCELLABLE);
        assert_eq!(spec.authorization_hosts, AUTHORIZATION_HOSTS);
        assert_eq!(spec.operations.len(), 4);
        assert_eq!(spec.copy.title["zh"], "飞书账号");
        let _ = std::fs::remove_dir_all(bin);
    }

    struct RecordingHost {
        cli_registered: std::sync::Mutex<bool>,
        skill_registered: std::sync::Mutex<bool>,
    }

    impl FeishuPluginHost for RecordingHost {
        fn register_cli_account(&self, _spec: FeishuPluginSpec) -> Result<(), FeishuError> {
            *self.cli_registered.lock().unwrap() = true;
            Ok(())
        }

        fn register_skill_provider(
            &self,
            provider: FeishuSkillProvider,
        ) -> Result<(), FeishuError> {
            assert_eq!(provider.candidate().summary.name, "feishu");
            *self.skill_registered.lock().unwrap() = true;
            Ok(())
        }
    }

    #[test]
    fn apply_registers_the_cli_before_the_embedded_skill() {
        let bin = bin_dir();
        let host = RecordingHost {
            cli_registered: std::sync::Mutex::new(false),
            skill_registered: std::sync::Mutex::new(false),
        };
        apply(
            &host,
            &Config {
                bin_dir: Some(bin.to_string_lossy().into_owned()),
            },
        )
        .unwrap();
        assert!(*host.cli_registered.lock().unwrap());
        assert!(*host.skill_registered.lock().unwrap());
        let _ = std::fs::remove_dir_all(bin);
    }
}
