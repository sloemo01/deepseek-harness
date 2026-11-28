//! Unit u143a: the optional browser iframe ScriptRealm provider.
//!
//! Native GPUI has no page global, iframe, or same-origin DOM objects, so the
//! realm state machine is implemented platform-neutrally over the [`dom`]
//! traits: a browser/WASM adapter backs the identical behavior with the real
//! same-origin iframe, while native hosts either supply a compatible confined
//! engine or reject admission through [`resolve`] instead of silently
//! downgrading browser semantics.

pub mod dom;
pub mod error;
pub mod realm;
pub mod signal;
pub mod url;

pub use error::{Cause, ScriptRealmError, Stage};
pub use realm::{
    IFrameScriptRealm, IFrameScriptRealmFactory, IFrameScriptRealmOptions,
    ScriptRealmCreateOptions, create_iframe_script_realm_factory,
};
pub use signal::{AbortController, AbortSignal};

/// Identity assigned by the owner of one execution environment, mirroring
/// the branded `ScriptRealmId` string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ScriptRealmId(pub String);

/// External classic script to load in an execution environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptRealmScript {
    pub url: String,
}

/// Provider plugin identity, mirroring the client plugin's `name`.
pub const PLUGIN_NAME: &str = "script-realm-iframe";

/// Registry injection the client plugin declares, mirroring `inject`.
pub const INJECT: [&str; 1] = ["scriptRealms"];

/// Exact provider name the plugin registers with the script-realms registry.
pub const PROVIDER_NAME: &str = "iframe";

/// The iframe implementation has no Host-side behavior, mirroring the Host
/// entry's empty `apply`.
pub fn apply() {}

/// Registration surface the client plugin uses: the script-realms registry
/// supplied through the kernel Client plugin. Kept minimal and self-contained
/// so the unit does not depend on another unit's registry representation.
pub trait ScriptRealmRegistrar<P: dom::PageDocumentDom> {
    /// Register one provider factory, mirroring
    /// `ctx.scriptRealms.register('iframe', factory)`. Duplicate names reject.
    fn register_iframe_factory(&mut self, name: &str, factory: IFrameScriptRealmFactory<P>);
}

/// Register the iframe implementation using this provider's page document,
/// mirroring the client plugin's `apply`. Registering allocates no iframe.
pub fn apply_client<P, R>(registry: &mut R, page_document: P)
where
    P: dom::PageDocumentDom,
    R: ScriptRealmRegistrar<P>,
{
    registry.register_iframe_factory(
        PROVIDER_NAME,
        create_iframe_script_realm_factory(realm::IFrameScriptRealmOptions {
            document: page_document,
        }),
    );
}

/// Admission for legacy configurations naming the browser realm.
pub const LEGACY_PROVIDER: &str = "iframe";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
    HeadlessExecution,
    BrowserGlobals,
    SharedPageReferences,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsupported {
    NoCompatibleProvider,
    BrowserGlobals,
    SharedPageReferences,
}

pub fn resolve<'a>(
    requirements: &[Requirement],
    headless_provider: Option<&'a str>,
) -> Result<&'a str, Unsupported> {
    for requirement in requirements {
        match requirement {
            Requirement::BrowserGlobals => return Err(Unsupported::BrowserGlobals),
            Requirement::SharedPageReferences => return Err(Unsupported::SharedPageReferences),
            Requirement::HeadlessExecution => {}
        }
    }
    if !requirements.contains(&Requirement::HeadlessExecution) {
        return Err(Unsupported::NoCompatibleProvider);
    }
    headless_provider
        .filter(|provider| !provider.is_empty() && *provider != LEGACY_PROVIDER)
        .ok_or(Unsupported::NoCompatibleProvider)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod admission_tests {
    use super::*;

    #[test]
    fn unsupported_browser_semantics_are_not_silently_mapped_to_headless() {
        assert_eq!(
            resolve(&[Requirement::HeadlessExecution], Some("legacy-node")),
            Ok("legacy-node")
        );
        assert_eq!(
            resolve(&[Requirement::SharedPageReferences], Some("legacy-node")),
            Err(Unsupported::SharedPageReferences)
        );
        assert_eq!(
            resolve(&[Requirement::HeadlessExecution], Some("iframe")),
            Err(Unsupported::NoCompatibleProvider)
        );
        assert_eq!(
            resolve(&[], Some("legacy-node")),
            Err(Unsupported::NoCompatibleProvider)
        );
    }
}
