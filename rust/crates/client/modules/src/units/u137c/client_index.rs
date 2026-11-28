//! Browser-half bootstrap export and enrollment helpers.

use std::sync::Arc;

use super::manifest::{
    ClientBootstrapModule, ClientModuleCreateOptions, ClientModuleLoaderTarget, parse_boot_manifest,
};
use super::system::ClientModuleSystem;

/// Build the live module system from the shell facade's materialized modules bundle.
pub fn create_client_module_system(
    target: Arc<ClientModuleLoaderTarget>,
    bootstrap_module: ClientBootstrapModule,
    options: ClientModuleCreateOptions,
) -> Result<Arc<ClientModuleSystem>, String> {
    ClientModuleSystem::new(super::manifest::ClientModuleSystemOptions {
        manifest: parse_boot_manifest(&options.boot)?,
        static_modules: options.static_modules,
        registration_target: target,
        bootstrap_module,
        load_bundle: options.load_bundle,
        resolve_asset: options.resolve_asset,
    })
}

/// Validate the Loader-internal object before enrollment as `ctx.modules`.
/// Native Cordis service publication is performed by the shell integration
/// layer; this predicate carries the exact bootstrap failure condition.
pub fn validate_client_module_system(system: Option<&ClientModuleSystem>) -> Result<(), String> {
    if system.is_some_and(|system| system.version() == ClientModuleSystem::VERSION) {
        Ok(())
    } else {
        Err("client-modules: the Loader has no client module system".to_owned())
    }
}
