//! Native mirror of the desktop bundle composition described by `tsdown.config.ts`.

/// Packages external to the main-process bundle. Native Rust has no runtime npm
/// externals, but preserving the exact boundary documents which oracle modules were
/// process-provided rather than shell-owned.
pub const MAIN_PROCESS_EXTERNAL_PACKAGE: &str = "electron";

/// Sandboxed preload externals in the oracle. They are listed for migration audits;
/// native GPUI does not expose or emulate their module system.
pub const PRELOAD_EXTERNAL_PACKAGES: [&str; 4] = ["electron", "events", "timers", "url"];

/// Worker entry points that had to be self-contained artifacts.
pub const STANDALONE_NODE_ENTRIES: [&str; 2] = ["operation-report-worker", "command-manager-entry"];

/// Sandboxed preload artifact names and their required CommonJS filenames.
pub const PRELOAD_ARTIFACTS: [&str; 5] = [
    "preload-app",
    "preload-welcome",
    "preload-platform-account",
    "preload-mandatory",
    "preload-update-dialog",
];

/// Client environment variable inlined as the one public build value.
pub const CLIENT_VERSION_DEFINE: &str = "process.env.DSH_CLIENT_VERSION";

/// Assets emitted beside the native welcome UI.
pub const SHELL_ASSETS: [&str; 6] = [
    "design-platform.css",
    "brand-font.css",
    "montserrat-regular.woff2",
    "montserrat-light.woff2",
    "montserrat-medium.woff2",
    "Montserrat-OFL.txt",
];

/// Whether a build input is legal for the shell bundle specification.
pub fn valid_preload_artifact(name: &str) -> bool {
    PRELOAD_ARTIFACTS.contains(&name)
}
