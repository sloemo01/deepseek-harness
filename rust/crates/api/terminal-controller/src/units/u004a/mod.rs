//! Migration unit `u004a` for `packages/api/terminal-controller`.
//!
//! The assigned input of this unit is `packages/api/terminal-controller/tsdown.config.ts` — the package's
//! TypeScript bundle configuration, not runtime behavior (the runtime behavior of the package is assigned to
//! units `u004b` and `u004c`). Cargo replaces tsdown as the build system in the Rust rewrite, so this module
//! preserves the bundle contract as data for the integration pass: which entries the package published and how
//! they were built.

/// The client-bundle entry points the TypeScript package published, verbatim from `tsdown.config.ts`:
/// `clientBundle(import.meta.dirname, ['lib/types/index.js'], { hostPhase: true })`.
///
/// In the Rust rewrite the crate root (`dsh-api-terminal-controller`) is the single artifact; integration agents
/// wiring the GPUI client and the Host split should treat this list as the oracle record of what the web bundle
/// imported: the package's public type surface plus its client entries, compiled for both compiler faces.
pub const CLIENT_BUNDLE_ENTRIES: &[&str] = &["lib/types/index.js"];

/// Whether the package's client bundle was built in the Host phase (`hostPhase: true`), meaning its Host-facing
/// output participated in the Host compiler face rather than shipping as a browser-only artifact. In the Rust
/// rewrite this corresponds to the crate being compiled natively for the Host process without a separate browser
/// bundle step.
pub const HOST_PHASE: bool = true;

/// The bundler input directory anchor (`import.meta.dirname`): the package root, i.e. all of
/// `packages/api/terminal-controller`. Recorded for completeness; cargo's crate root is
/// `rust/crates/api/terminal-controller`.
pub const ORACLE_PACKAGE_ROOT: &str = "packages/api/terminal-controller";
