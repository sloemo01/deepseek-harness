//! Rust port of `packages/util/http-proxy` (unit `u081b`).
//!
//! The module split mirrors the source package: [`policy`] is transport-free
//! resolution and matching, while [`install`] owns process-wide installation
//! state, child-environment projection, and native route dispatchers.

pub mod install;
pub mod policy;

pub use install::{
    DispatcherOptions, ProxyError, ProxyInstallation, ProxyRoute, RouteDispatcher,
    cleared_proxy_env, create_route_dispatcher, install_proxy_from_environment,
    proxy_environment_for_child, proxy_route_for,
};
pub use policy::{
    DIRECT_POLICY, EnvLookup, LOOPBACK_NO_PROXY, POLICY_ENV_NAMES, PROXY_ENV_NAMES, PolicyEnvNames,
    ProxyDiagnostic, ProxyDiagnosticKind, ProxyPolicy, ProxyResolution, ProxySource,
    bypasses_proxy, is_loopback_host, is_supported_proxy_url, proxy_for_url, resolve_proxy_policy,
};
pub use reqwest::Url;
