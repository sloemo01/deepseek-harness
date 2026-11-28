//! Harness home-path resolution semantics mirrored from `packages/util/home-paths`.
//!
//! Duplicated inside this unit because migration lanes may not add dependency
//! edges to sibling crates without editing the shared workspace lockfile; an
//! integration pass should replace these with `dsh-home-paths` once dependency
//! reconciliation is allowed.

use crate::units::u028b::nodepath;

/// Directory name for the default DeepSeek Harness home under the OS home.
pub const DSH_HOME_DIR_NAME: &str = ".dsh";
/// Stable user-facing display form for the default DeepSeek Harness home.
pub const DEFAULT_DSH_HOME_DISPLAY: &str = "~/.dsh";
/// Environment variable that overrides the default DeepSeek Harness home.
pub const DSH_HOME_ENV: &str = "DSH_HOME";
/// Directory name for the default shared agent configuration root under the OS home.
pub const AGENTS_HOME_DIR_NAME: &str = ".agents";
/// Stable user-facing display form for the default shared agent configuration root.
pub const DEFAULT_AGENTS_HOME_DISPLAY: &str = "~/.agents";
/// Environment variable that overrides the default shared agent configuration root.
pub const AGENTS_HOME_ENV: &str = "DSH_AGENTS_HOME";

fn home_dir() -> String {
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return home.to_string_lossy().into_owned();
    }
    if let Some(home) = std::env::var_os("USERPROFILE")
        && !home.is_empty()
    {
        return home.to_string_lossy().into_owned();
    }
    "/".to_string()
}

/// Resolve the default DeepSeek Harness home.
pub fn default_dsh_home() -> String {
    nodepath::join(&[&home_dir(), DSH_HOME_DIR_NAME])
}

/// Resolve the default shared agent configuration root.
pub fn default_agents_home() -> String {
    nodepath::join(&[&home_dir(), AGENTS_HOME_DIR_NAME])
}

/// Expand supported tilde prefixes against the operating-system home.
pub fn expand_home_path(path: &str) -> String {
    if path == "~" {
        return home_dir();
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        return nodepath::join(&[&home_dir(), rest]);
    }
    path.to_string()
}

fn resolve_root(configured: Option<&str>, env_name: &str, fallback: fn() -> String) -> String {
    let from_env = std::env::var(env_name).ok();
    let selected = match configured {
        Some(value) => value.to_string(),
        None => match from_env {
            Some(value) if !value.trim().is_empty() => value,
            _ => fallback(),
        },
    };
    nodepath::resolve(&[&expand_home_path(&selected)])
}

/// Resolve the single-root DeepSeek Harness home.
pub fn resolve_dsh_home(configured: Option<&str>) -> String {
    resolve_root(configured, DSH_HOME_ENV, default_dsh_home)
}

/// Resolve the shared agent configuration root.
pub fn resolve_agents_home(configured: Option<&str>) -> String {
    resolve_root(configured, AGENTS_HOME_ENV, default_agents_home)
}

fn root_display(
    resolved_root: &str,
    default_root: &str,
    default_label: &str,
    env_name: &str,
) -> String {
    if resolved_root == nodepath::resolve(&[default_root]) {
        default_label.to_string()
    } else {
        format!("${env_name}")
    }
}

/// Symbolic user-facing label for the resolved harness home.
pub fn dsh_home_display(resolved_root: &str) -> String {
    root_display(
        resolved_root,
        &default_dsh_home(),
        DEFAULT_DSH_HOME_DISPLAY,
        DSH_HOME_ENV,
    )
}

/// Symbolic user-facing label for the resolved shared agents root.
pub fn agents_home_display(resolved_root: &str) -> String {
    root_display(
        resolved_root,
        &default_agents_home(),
        DEFAULT_AGENTS_HOME_DISPLAY,
        AGENTS_HOME_ENV,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expands_to_home() {
        assert_eq!(expand_home_path("~"), home_dir());
        assert!(expand_home_path("~/x").ends_with("/x"));
        assert_eq!(expand_home_path("/var/x"), "/var/x");
    }
}
