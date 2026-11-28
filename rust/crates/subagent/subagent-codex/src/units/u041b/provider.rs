use super::run::{
    CodexErrorSink, CodexRunSpec, CodexSpawnCallback, CodexStartError, DEFAULT_DISPOSE_GRACE_MS,
    MAX_TIMER_DELAY_MS, SubagentRun, codex_startup_failure, start_codex_run,
};
use super::types::{AbortSignal, ContentBlock, NO_START_CAPABILITIES, SubagentCapabilities};
use super::wire::{CodexPermissionMode, DEFAULT_CODEX_PERMISSION_MODE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};

pub const PLUGIN_NAME: &str = "subagent-codex";
pub const INJECT: [&str; 2] = ["subagents", "subprocess"];
pub const DEFAULT_PROVIDER_NAME: &str = "codex";

/// Deployment-owned model, permission, environment, and process-release settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default = "default_provider_name")]
    pub provider_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub permission_mode: CodexPermissionMode,
    #[serde(default = "default_dispose_grace")]
    pub dispose_grace_ms: f64,
}

fn default_provider_name() -> String {
    DEFAULT_PROVIDER_NAME.into()
}
fn default_dispose_grace() -> f64 {
    DEFAULT_DISPOSE_GRACE_MS as f64
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider_name: default_provider_name(),
            model: None,
            env: BTreeMap::new(),
            permission_mode: DEFAULT_CODEX_PERMISSION_MODE,
            dispose_grace_ms: default_dispose_grace(),
        }
    }
}

impl Config {
    /// Schema defaults plus the deployment timing validation owned by `apply`.
    pub fn validate(&self) -> Result<(), String> {
        if self.provider_name.is_empty() {
            return Err("subagent-codex: providerName must not be empty".into());
        }
        if self.model.as_deref().is_some_and(str::is_empty) {
            return Err("subagent-codex: model must not be empty".into());
        }
        assert_positive_finite("subagent-codex", "disposeGraceMs", self.dispose_grace_ms)?;
        if self.dispose_grace_ms > MAX_TIMER_DELAY_MS as f64 {
            return Err(format!(
                "subagent-codex: disposeGraceMs must be no greater than {MAX_TIMER_DELAY_MS}"
            ));
        }
        Ok(())
    }
}

pub fn assert_positive_finite(prefix: &str, name: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("{prefix}: {name} must be a positive finite number"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodedError {
    pub code: &'static str,
    pub message: String,
}

impl CodedError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CodedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for CodedError {}

fn enterable_directory(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Rust's standard library exposes no effective-credentials access(2)
        // wrapper. This mode-bit check is the narrow local facade; integration
        // with the real subprocess service should replace it with a platform
        // exact access probe.
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Assert `cwd` can actually host the child: absolute and an enterable directory.
pub fn assert_usable_cwd(prefix: &str, label: &str, cwd: &str) -> Result<String, CodedError> {
    let path = Path::new(cwd);
    if !path.is_absolute() {
        return Err(CodedError::new(
            "INVALID_CWD",
            format!("{prefix}: {label} must be an absolute path: {cwd}"),
        ));
    }
    if !enterable_directory(path) {
        return Err(CodedError::new(
            "INVALID_CWD",
            format!("{prefix}: {label} is not an accessible directory: {cwd}"),
        ));
    }
    Ok(cwd.into())
}

/// Provider-facing request with an absolute directory selected before startup.
pub struct ResolvedSubagentStartRequest {
    pub cwd: String,
    pub prompt: Vec<ContentBlock>,
    pub signal: AbortSignal,
}

pub type CodexLogger = Arc<dyn Fn(&str) + Send + Sync>;

/// Profile-named Codex one-shot subagent provider.
pub struct CodexProvider {
    pub name: String,
    pub capabilities: SubagentCapabilities,
    pub inherits_parent_context: bool,
    config: Config,
    spawn: CodexSpawnCallback,
    logger: CodexLogger,
}

impl CodexProvider {
    pub fn new(
        name: String,
        config: Config,
        spawn: CodexSpawnCallback,
        logger: CodexLogger,
    ) -> Self {
        Self {
            name,
            capabilities: NO_START_CAPABILITIES,
            inherits_parent_context: false,
            config,
            spawn,
            logger,
        }
    }

    /// Start one child after exact cwd validation and aborted-start precedence.
    pub async fn start(
        &self,
        request: ResolvedSubagentStartRequest,
    ) -> Result<SubagentRun, CodexStartError> {
        let cwd = match assert_usable_cwd("subagent-codex", "child cwd", &request.cwd) {
            Ok(cwd) => cwd,
            Err(error) => {
                if request.signal.aborted() {
                    return Err(CodexStartError::Message(
                        "subagent-codex: request was aborted before app-server startup".into(),
                    ));
                }
                return Err(CodexStartError::Run(codex_startup_failure(error.message)));
            }
        };
        let logger = self.logger.clone();
        let name = self.name.clone();
        let on_error: CodexErrorSink = Arc::new(move |error, stop_reason| {
            logger(&format!(
                "subagent-codex \"{name}\": child run failed ({}): {}",
                stop_reason.as_str(),
                error.message
            ));
        });
        start_codex_run(
            super::run::SubagentStartRequest {
                prompt: request.prompt,
                signal: request.signal,
            },
            CodexRunSpec {
                cwd,
                model: self.config.model.clone(),
                permission_mode: self.config.permission_mode,
                env: self.config.env.clone(),
                dispose_grace_ms: self.config.dispose_grace_ms,
                spawn: self.spawn.clone(),
                on_error: Some(on_error),
            },
        )
        .await
    }
}

/// Narrow local facade for `ctx.subagents` while the cross-lane Rust runtime
/// remains a migration placeholder. It preserves the registry contract needed
/// by this provider: unique names, lookup, and removal ownership.
pub struct ProviderRegistry {
    providers: Mutex<HashMap<String, Arc<CodexProvider>>>,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self {
            providers: Mutex::new(HashMap::new()),
        }
    }
}

impl ProviderRegistry {
    pub fn register_provider(
        self: &Arc<Self>,
        provider: CodexProvider,
    ) -> Result<ProviderRegistration, CodedError> {
        let name = provider.name.clone();
        let provider = Arc::new(provider);
        let mut providers = self.providers.lock().expect("provider registry poisoned");
        if providers.contains_key(&name) {
            return Err(CodedError::new(
                "DUPLICATE_PROVIDER",
                format!("a subagent provider named \"{name}\" is already registered"),
            ));
        }
        providers.insert(name.clone(), provider.clone());
        drop(providers);
        Ok(ProviderRegistration {
            registry: Arc::downgrade(self),
            name,
            provider,
        })
    }

    pub fn get_provider(&self, name: &str) -> Option<Arc<CodexProvider>> {
        self.providers
            .lock()
            .expect("provider registry poisoned")
            .get(name)
            .cloned()
    }
}

/// HMR-style ownership of one registration. Dropping or disposing removes only
/// the exact provider instance it registered.
pub struct ProviderRegistration {
    registry: Weak<ProviderRegistry>,
    name: String,
    provider: Arc<CodexProvider>,
}

impl ProviderRegistration {
    pub fn dispose(self) {}
}

impl Drop for ProviderRegistration {
    fn drop(&mut self) {
        let Some(registry) = self.registry.upgrade() else {
            return;
        };
        let mut providers = registry
            .providers
            .lock()
            .expect("provider registry poisoned");
        if providers
            .get(&self.name)
            .is_some_and(|registered| Arc::ptr_eq(registered, &self.provider))
        {
            providers.remove(&self.name);
        }
    }
}

/// Register one Profile-named Codex provider in the local registry facade.
pub fn apply(
    registry: &Arc<ProviderRegistry>,
    config: Config,
    spawn: CodexSpawnCallback,
    logger: CodexLogger,
) -> Result<ProviderRegistration, String> {
    config.validate()?;
    registry
        .register_provider(CodexProvider::new(
            config.provider_name.clone(),
            config,
            spawn,
            logger,
        ))
        .map_err(|error| error.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_and_validation_are_exact() {
        let config = Config::default();
        assert_eq!(config.provider_name, "codex");
        assert_eq!(config.model, None);
        assert_eq!(config.permission_mode, CodexPermissionMode::Never);
        assert_eq!(config.dispose_grace_ms, 3_000.0);
        config.validate().unwrap();
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                Config {
                    dispose_grace_ms: value,
                    ..Config::default()
                }
                .validate()
                .unwrap_err(),
                "subagent-codex: disposeGraceMs must be a positive finite number"
            );
        }
        assert_eq!(
            Config {
                dispose_grace_ms: MAX_TIMER_DELAY_MS as f64 + 1.0,
                ..Config::default()
            }
            .validate()
            .unwrap_err(),
            format!("subagent-codex: disposeGraceMs must be no greater than {MAX_TIMER_DELAY_MS}")
        );
    }

    #[test]
    fn cwd_validation_rejects_relative_and_missing_paths() {
        assert_eq!(
            assert_usable_cwd("subagent-codex", "child cwd", "relative").unwrap_err(),
            CodedError::new(
                "INVALID_CWD",
                "subagent-codex: child cwd must be an absolute path: relative"
            )
        );
        let missing = format!("/definitely-missing-{}", uuid::Uuid::new_v4());
        assert_eq!(
            assert_usable_cwd("subagent-codex", "child cwd", &missing)
                .unwrap_err()
                .message,
            format!("subagent-codex: child cwd is not an accessible directory: {missing}")
        );
    }
}
