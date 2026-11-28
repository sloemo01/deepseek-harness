//! Cordis-plugin-shaped configuration validation and exact-route construction.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use dsh_prelude::anyhow;
use serde::{Deserialize, Serialize};

use super::body::MAX_SAFE_INTEGER;
use super::facades::{
    CredentialRef, CredentialRefError, GitHubCredentialResolver, GitHubWebhookDispatcher,
    WebhookWarnLogger,
};
use super::handler::GitHubWebhookHandler;
use super::types::GitHubWebhookHandlerConfig;

/// Cordis function-plugin name.
pub const NAME: &str = "webhook-github";
/// Host services required before the exact route can register.
pub const INJECT: [&str; 3] = ["webServer", "webhookRuntime", "credentials"];

/// Required GitHub ingress configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Adapter instance name carried to rules.
    pub source: String,
    /// Exact absolute route path.
    pub path: String,
    /// Credential reference containing the shared webhook secret.
    pub secret_env: String,
    /// Positive raw body ceiling in bytes.
    pub max_body_bytes: u64,
}

/// Route match kind. Only exact routes are constructed by this plugin, but the explicit enum keeps
/// the cross-lane webserver contract visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebRouteKind {
    Exact,
}

impl WebRouteKind {
    /// TypeScript wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
        }
    }
}

/// Route authentication policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebAuthPolicy {
    Anonymous,
}

impl WebAuthPolicy {
    /// TypeScript wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
        }
    }
}

/// One exact anonymous route registration owned by the host webserver integration.
pub struct GitHubWebhookRoute {
    /// Exact pathname match.
    pub kind: WebRouteKind,
    /// Anonymous because authentication is the GitHub HMAC itself.
    pub auth: WebAuthPolicy,
    /// Exact absolute route path.
    pub path: String,
    /// Handler owning the response lifecycle.
    pub handler: GitHubWebhookHandler,
}

/// Disposer returned by the host webserver for a registered route.
pub type RouteDisposer = Box<dyn FnOnce() + Send + 'static>;

/// Narrow host-webserver registration seam.
///
/// INTEGRATION POINT (`dsh-host-webserver`, unit `u007c`): adapt `GitHubWebhookRoute` to the real
/// `WebRoute` and return its effect disposer. Registration must be synchronous like the oracle's
/// route registration inside `ctx.effect`, and disposal must remove exactly this route.
pub trait WebRouteRegistrar: Send + Sync {
    /// Register one route and return its removal effect.
    fn register(&self, route: GitHubWebhookRoute) -> anyhow::Result<RouteDisposer>;
}

/// Configuration or registration failure before the endpoint becomes visible.
#[derive(Debug)]
pub enum ApplyError {
    /// The source or path failed oracle validation.
    Config(String),
    /// The credential reference is outside the oracle grammar.
    CredentialRef(CredentialRefError),
    /// The host webserver failed registration.
    Registration(anyhow::Error),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(message) => formatter.write_str(message),
            Self::CredentialRef(error) => error.fmt(formatter),
            Self::Registration(error) => error.fmt(formatter),
        }
    }
}

impl Error for ApplyError {}

/// Validate route and source facts that static types cannot express.
fn validate_config(config: &Config) -> Result<CredentialRef, ApplyError> {
    if config.source.trim() != config.source || config.source.is_empty() {
        return Err(ApplyError::Config(
            "webhook-github source must be a non-empty trimmed string".to_owned(),
        ));
    }
    if !config.path.starts_with('/')
        || config.path == "/"
        || config.path.ends_with('/')
        || config.path.contains('?')
        || config.path.contains('#')
    {
        return Err(ApplyError::Config(
            "webhook-github path must be an absolute non-root pathname without a trailing slash, query, or fragment"
                .to_owned(),
        ));
    }
    if config.max_body_bytes == 0 || config.max_body_bytes > MAX_SAFE_INTEGER {
        return Err(ApplyError::Config(
            "webhook-github maxBodyBytes must be an integer between 1 and Number.MAX_SAFE_INTEGER"
                .to_owned(),
        ));
    }
    CredentialRef::new(config.secret_env.clone()).map_err(ApplyError::CredentialRef)
}

/// Validate configuration and construct the exact anonymous route, without registering it.
pub fn create_github_webhook_route(
    config: &Config,
    credentials: Arc<dyn GitHubCredentialResolver>,
    runtime: Arc<dyn GitHubWebhookDispatcher>,
    logger: Arc<dyn WebhookWarnLogger>,
) -> Result<GitHubWebhookRoute, ApplyError> {
    let secret_env = validate_config(config)?;
    Ok(GitHubWebhookRoute {
        kind: WebRouteKind::Exact,
        auth: WebAuthPolicy::Anonymous,
        path: config.path.clone(),
        handler: GitHubWebhookHandler::new(
            GitHubWebhookHandlerConfig {
                source: config.source.clone(),
                secret_env,
                max_body_bytes: config.max_body_bytes,
            },
            credentials,
            runtime,
            logger,
        ),
    })
}

/// Register one signed GitHub endpoint on the injected webserver facade.
///
/// This is the Rust equivalent of the function plugin's `apply`: validate first, register one exact
/// anonymous route synchronously, and return the route-removal disposer owned by the plugin fiber.
pub fn apply(
    config: &Config,
    registrar: &dyn WebRouteRegistrar,
    credentials: Arc<dyn GitHubCredentialResolver>,
    runtime: Arc<dyn GitHubWebhookDispatcher>,
    logger: Arc<dyn WebhookWarnLogger>,
) -> Result<RouteDisposer, ApplyError> {
    let route = create_github_webhook_route(config, credentials, runtime, logger)?;
    registrar.register(route).map_err(ApplyError::Registration)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> Config {
        Config {
            source: "primary".to_owned(),
            path: "/github".to_owned(),
            secret_env: "DSH_GITHUB_WEBHOOK_SECRET".to_owned(),
            max_body_bytes: 1024,
        }
    }

    #[test]
    fn rejects_invalid_config_before_route_registration() {
        for mutate in [
            (|config: &mut Config| config.source.clear()) as fn(&mut Config),
            |config| config.source = " primary".to_owned(),
            |config| config.path = "github".to_owned(),
            |config| config.path = "/".to_owned(),
            |config| config.path = "/github/".to_owned(),
            |config| config.path = "/github?q=1".to_owned(),
            |config| config.path = "/github#x".to_owned(),
        ] {
            let mut config = valid();
            mutate(&mut config);
            assert!(matches!(
                validate_config(&config),
                Err(ApplyError::Config(_))
            ));
        }
        let mut config = valid();
        config.secret_env = "not valid".to_owned();
        assert!(matches!(
            validate_config(&config),
            Err(ApplyError::CredentialRef(_))
        ));
    }
}
