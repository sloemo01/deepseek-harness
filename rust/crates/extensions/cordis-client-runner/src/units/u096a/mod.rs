//! Migration unit `u096a` for the package entry and TypeScript bundle contract.
//!
//! The Host half of `packages/extensions/cordis-client-runner/src/index.ts` is
//! deliberately empty: the row exists so the package appears in the host Loader,
//! while the browser capability is discovered through the package metadata's
//! `dsh.client` declaration. Cargo replaces tsdown in the Rust rewrite, so the
//! bundle configuration is preserved here as data rather than as a build step.

/// Host plugin body: the node half contributes no behavior.
pub fn apply() {}

/// Client bundle entries requested from the shared TypeScript client bundler.
///
/// The oracle is `clientBundle(import.meta.dirname, ['lib/types/index.js'])`.
/// In the native rewrite the crate itself is the artifact; this constant keeps
/// the exact public type-entry inventory available to integration validation.
pub const CLIENT_BUNDLE_ENTRIES: &[&str] = &["lib/types/index.js"];

/// Package root anchor passed as `import.meta.dirname` to the oracle bundler.
pub const ORACLE_PACKAGE_ROOT: &str = "packages/extensions/cordis-client-runner";
