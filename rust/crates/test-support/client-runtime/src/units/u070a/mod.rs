//! Migration unit `u070a` for `packages/test-support/client-runtime`.
//!
//! The assigned input of this unit is `packages/test-support/client-runtime/tsdown.config.ts` — the package's
//! TypeScript bundle configuration, not runtime behavior (the runtime behavior of the package is assigned to
//! sibling units). Cargo replaces tsdown as the build system in the Rust rewrite, so this module preserves the
//! bundle contract as data for the integration pass: which entry the package published and which build face owned
//! it.

/// The Node library entry points the TypeScript package published, verbatim from `tsdown.config.ts`:
/// `clientLibrary(import.meta.dirname, ['lib/types/index.js'])`.
///
/// In the Rust rewrite the crate root (`dsh-test-support-client-runtime`) is the single artifact; integration
/// agents can treat this list as the oracle record of the compiled JavaScript entries through which the package's
/// test-runtime API was consumed.
pub const CLIENT_LIBRARY_ENTRIES: &[&str] = &["lib/types/index.js"];

/// Whether the TypeScript package emitted its library only in the Client build face.
///
/// `clientLibrary` wraps the package library in `clientOnly`, so a Host-face tsdown invocation emitted the shared
/// skip-workspace config while the Client face emitted this package's Node library. The Rust crate compiles
/// natively in every target that references it and has no separate browser-bundle step.
pub const CLIENT_ONLY_BUILD: bool = true;

/// The bundler input directory anchor (`import.meta.dirname`): the package root, i.e. all of
/// `packages/test-support/client-runtime`. Recorded for completeness; cargo's crate root is
/// `rust/crates/test-support/client-runtime`.
pub const ORACLE_PACKAGE_ROOT: &str = "packages/test-support/client-runtime";
