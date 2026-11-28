//! Shared browser platform-module table carried by the web shell contract.
//!
//! The native shell does not load React or TypeScript bundles. These specifiers remain
//! the serialized build contract that Host manifests and migration tooling compare
//! against when they translate dynamic browser rows into native registrations.

/// The module specifiers the shell shares into the frozen module table.
pub const PLATFORM_MODULES: [&str; 11] = [
    "react",
    "react/jsx-runtime",
    "react-dom",
    "react-dom/client",
    "@deepseek-ai/cordis",
    "zod",
    "@tanstack/react-virtual",
    "@deepseek-ai/dsh-client-store",
    "@deepseek-ai/dsh-client-ui-slots",
    "@deepseek-ai/dsh-client-ui-primitives",
    "@deepseek-ai/dsh-client-ui-dockkit",
];

/// Named export carrying the module manifest of a `staticLinked` library.
pub const STATIC_MODULE_MANIFEST_EXPORT: &str = "__$dsh_client_module_manifest";

/// Client-bundle specifiers whose factories the parser preloads before shell boot.
pub const PRELOADED_CLIENT_EXTERNALS: [&str; 0] = [];

/// One platform module specifier accepted by the shell seed table.
pub fn is_platform_module(specifier: &str) -> bool {
    PLATFORM_MODULES.contains(&specifier)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platform_table_matches_the_serialized_shell_contract() {
        assert_eq!(PLATFORM_MODULES[0], "react");
        assert_eq!(PLATFORM_MODULES[10], "@deepseek-ai/dsh-client-ui-dockkit");
        assert!(is_platform_module("@deepseek-ai/cordis"));
        assert!(!is_platform_module("@deepseek-ai/dsh-client-ui-chat"));
        assert!(PRELOADED_CLIENT_EXTERNALS.is_empty());
        assert_eq!(
            STATIC_MODULE_MANIFEST_EXPORT,
            "__$dsh_client_module_manifest"
        );
    }
}
