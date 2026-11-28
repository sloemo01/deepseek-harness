//! Copy plumbing of the Plugins page: the oracle's `t` translate function
//! bound to the active language, plus the [`CopyContext`] bridge the shared
//! Versions/Update presentation (`u153c`) consumes.

use super::super::u153b::{
    presentation::{Translate, management_text, registry_text, restart_text, translate},
    protocol::RestartReason,
};
use super::super::u153c::versions::{CopyContext, ManagementError};

/// Translate function of the page, bound to one language tag.
///
/// The oracle binds `ctx.locale.bind('pluginManager')`; `u153b`'s message
/// tables carry the verbatim dictionaries and the fallback chain, so the
/// closure is a exact reproduction of the web behavior.
pub fn bound_translate(language: &str) -> impl Fn(&str, &[(&str, &str)]) -> String + '_ {
    move |key, values| translate(language, key, values)
}

/// Copy surface the render adapter threads through every component.
pub struct PageCopy {
    /// BCP-47 language tag of the active UI locale.
    pub language: String,
}

impl PageCopy {
    pub fn new(language: impl Into<String>) -> Self {
        Self {
            language: language.into(),
        }
    }

    /// One dictionary string with `{name}` interpolation, as the oracle's `t`.
    pub fn text(&self, key: &str, values: &[(&str, &str)]) -> String {
        translate(&self.language, key, values)
    }

    /// One dictionary string without interpolation.
    pub fn t(&self, key: &str) -> String {
        translate(&self.language, key, &[])
    }

    /// Borrow this copy as the `Translate` trait object the shared
    /// presentation functions consume.
    pub fn as_translate(&self) -> Box<Translate<'_>> {
        let language = self.language.clone();
        Box::new(move |key, values| translate(&language, key, values))
    }
}

/// Bridge from the page copy to the Versions/Update presentation contract.
///
/// `management_error` and `restart_notice` arrive here with the oracle's
/// wire spellings (dash-separated codes), so the bridge resolves them back
/// to the typed reasons the shared presentation tables key on.
pub struct VersionsCopy<'a> {
    pub copy: &'a PageCopy,
}

impl VersionsCopy<'_> {
    fn translate_fn(&self) -> impl Fn(&str, &[(&str, &str)]) -> String + '_ {
        let language = self.copy.language.clone();
        move |key, values| translate(&language, key, values)
    }
}

impl CopyContext for VersionsCopy<'_> {
    fn text(&self, key: &str, args: &[(&str, &str)]) -> String {
        translate(&self.copy.language, key, args)
    }

    fn registry_name(&self, registry: &super::super::u153c::versions::Registry) -> String {
        let t = self.translate_fn();
        registry_text(registry.as_deref(), None, &t).0
    }

    fn management_error(&self, error: Option<&ManagementError>) -> String {
        let Some(error) = error else {
            return String::new();
        };
        let t = self.translate_fn();
        let diagnostic = error
            .fields
            .iter()
            .find(|(name, _)| name == "diagnostic")
            .map(|(_, value)| value.as_str());
        match parse_error_code(&error.code) {
            Some(code) => management_text(code, diagnostic, &[], false, &t),
            // Codes outside the management protocol read as their reason or verbatim.
            None => diagnostic.unwrap_or(&error.code).to_owned(),
        }
    }

    fn restart_notice(&self, reason: Option<&str>) -> String {
        let t = self.translate_fn();
        let typed = reason.and_then(parse_restart_reason);
        restart_text("restartNotice", typed, &t)
    }
}

/// Wire spelling of a management error code back to its typed discriminant.
pub fn parse_error_code(code: &str) -> Option<super::super::u153b::protocol::ErrorCode> {
    use super::super::u153b::protocol::ErrorCode as E;
    Some(match code {
        "management-required" => E::ManagementRequired,
        "unaddressable" => E::Unaddressable,
        "unknown-plugin" => E::UnknownPlugin,
        "invalid-spec" => E::InvalidSpec,
        "already-installed" => E::AlreadyInstalled,
        "ambiguous-install" => E::AmbiguousInstall,
        "not-bundle" => E::NotBundle,
        "not-removable" => E::NotRemovable,
        "stop-profile" => E::StopProfile,
        "bundle-in-use" => E::BundleInUse,
        "stale-approval" => E::StaleApproval,
        "incompatible-version" => E::IncompatibleVersion,
        "unsupported-platform" => E::UnsupportedPlatform,
        "unexpected-package" => E::UnexpectedPackage,
        "operation-error" => E::OperationError,
        _ => return None,
    })
}

/// Wire spelling of a restart reason back to its typed discriminant.
pub fn parse_restart_reason(reason: &str) -> Option<RestartReason> {
    Some(match reason {
        "no-hmr" => RestartReason::NoHmr,
        "package-moved" => RestartReason::PackageMoved,
        "host-module" => RestartReason::HostModule,
        "unmanaged-plugin" => RestartReason::UnmanagedPlugin,
        "module-comparison" => RestartReason::ModuleComparison,
        _ => return None,
    })
}
