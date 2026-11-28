//! Shared filesystem path helpers for DeepSeek Harness user data.

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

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

fn home_dir() -> PathBuf {
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(home);
    }
    if let Some(home) = env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
        return PathBuf::from(home);
    }
    PathBuf::from("/")
}

/// Lexically normalize a path after resolving it against the process current
/// directory, mirroring Node's `path.resolve` for ordinary POSIX paths.
pub fn resolve_path(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    let mut combined = if path.is_absolute() {
        PathBuf::new()
    } else {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
    };
    combined.push(path);
    let mut out = PathBuf::new();
    for component in combined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn join_segments(base: PathBuf, segments: &[&str]) -> PathBuf {
    let mut out = base;
    for segment in segments {
        out.push(segment);
    }
    resolve_path(out)
}

/// Give a native filesystem watcher one canonical spelling of a path, even
/// when its final components do not exist yet.
pub async fn canonicalize_watch_path(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let mut current = resolve_path(path);
    let mut missing: Vec<OsString> = Vec::new();
    loop {
        match dsh_prelude::tokio::fs::canonicalize(&current).await {
            Ok(canonical) => {
                if !missing.is_empty() {
                    // Opening the resolved ancestor preserves the cross-platform
                    // enumerable-directory requirement for a missing suffix.
                    let mut directory = dsh_prelude::tokio::fs::read_dir(&canonical).await?;
                    drop(directory.next_entry().await?);
                }
                let mut result = canonical;
                for component in missing.iter().rev() {
                    result.push(component);
                }
                return Ok(result);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(parent) = current.parent().map(Path::to_path_buf) else {
                    return Err(error);
                };
                if parent == current {
                    return Err(error);
                }
                if let Some(name) = current.file_name() {
                    missing.push(name.to_os_string());
                }
                current = parent;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Resolve the default DeepSeek Harness home using platform path rules.
pub fn default_dsh_home() -> PathBuf {
    home_dir().join(DSH_HOME_DIR_NAME)
}

/// Resolve the default shared agent configuration root.
pub fn default_agents_home() -> PathBuf {
    home_dir().join(AGENTS_HOME_DIR_NAME)
}

/// Expand supported tilde prefixes against the operating-system home.
pub fn expand_home_path(path: &str) -> PathBuf {
    if path == "~" {
        home_dir()
    } else if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        home_dir().join(rest)
    } else {
        PathBuf::from(path)
    }
}

fn resolve_root(
    configured: Option<&str>,
    env_map: &HashMap<String, String>,
    env_name: &str,
    fallback: impl FnOnce() -> PathBuf,
) -> PathBuf {
    let selected = configured
        .map(ToOwned::to_owned)
        .or_else(|| {
            env_map
                .get(env_name)
                .filter(|value| !value.trim().is_empty())
                .cloned()
        })
        .map_or_else(fallback, |value| expand_home_path(&value));
    resolve_path(selected)
}

/// Resolve the single-root DeepSeek Harness home. Precedence is explicit
/// configuration, `$DSH_HOME`, then `~/.dsh`; blank environment values are unset.
pub fn resolve_dsh_home(configured: Option<&str>, env_map: &HashMap<String, String>) -> PathBuf {
    resolve_root(configured, env_map, DSH_HOME_ENV, default_dsh_home)
}

/// Resolve the single-root DeepSeek Harness home from the process environment.
pub fn resolve_dsh_home_env(configured: Option<&str>) -> PathBuf {
    resolve_dsh_home(configured, &env::vars().collect())
}

/// Resolve the shared agent configuration root.
pub fn resolve_agents_home(configured: Option<&str>, env_map: &HashMap<String, String>) -> PathBuf {
    resolve_root(configured, env_map, AGENTS_HOME_ENV, default_agents_home)
}

/// Resolve the shared agent configuration root from the process environment.
pub fn resolve_agents_home_env(configured: Option<&str>) -> PathBuf {
    resolve_agents_home(configured, &env::vars().collect())
}

/// Join path segments onto the resolved DeepSeek Harness home.
pub fn dsh_home_path(segments: &[&str]) -> PathBuf {
    join_segments(resolve_dsh_home_env(None), segments)
}

/// Harness home category, named after XDG Base Directory kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DshHomeCategory {
    Config,
    Data,
    State,
    Cache,
    Backup,
}

impl DshHomeCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Data => "data",
            Self::State => "state",
            Self::Cache => "cache",
            Self::Backup => "backup",
        }
    }
}

/// A category directory under an optionally explicit Harness home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DshPathLocation {
    pub category: DshHomeCategory,
    pub dsh_home: Option<&'static str>,
}

/// Join path segments onto one category directory of the Harness home without creating it.
pub fn dsh_path(category: DshHomeCategory, segments: &[&str]) -> PathBuf {
    dsh_path_at(category, None, segments)
}

/// Join path segments onto one category directory, optionally overriding the Harness home.
pub fn dsh_path_at(
    category: DshHomeCategory,
    dsh_home: Option<&str>,
    segments: &[&str],
) -> PathBuf {
    let mut base = resolve_dsh_home_env(dsh_home);
    base.push(category.as_str());
    join_segments(base, segments)
}

/// Join path segments onto the resolved Harness home's `cache` directory.
pub fn dsh_cache_path(segments: &[&str]) -> PathBuf {
    dsh_path(DshHomeCategory::Cache, segments)
}

fn root_display(
    resolved_root: &Path,
    default_root: PathBuf,
    default_label: &'static str,
    env_name: &'static str,
) -> String {
    if resolved_root == resolve_path(default_root) {
        default_label.to_string()
    } else {
        format!("${env_name}")
    }
}

/// Describe a resolved harness home symbolically for user-facing display.
pub fn dsh_home_display(resolved_home: impl AsRef<Path>) -> String {
    root_display(
        resolved_home.as_ref(),
        default_dsh_home(),
        DEFAULT_DSH_HOME_DISPLAY,
        DSH_HOME_ENV,
    )
}

/// Describe a resolved shared agent configuration root symbolically.
pub fn agents_home_display(resolved_home: impl AsRef<Path>) -> String {
    root_display(
        resolved_home.as_ref(),
        default_agents_home(),
        DEFAULT_AGENTS_HOME_DISPLAY,
        AGENTS_HOME_ENV,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_and_blank_environment_match_oracle() {
        let env = HashMap::from([(DSH_HOME_ENV.to_string(), "   ".to_string())]);
        assert_eq!(
            resolve_dsh_home(None, &env),
            resolve_path(default_dsh_home())
        );
        let env = HashMap::from([(DSH_HOME_ENV.to_string(), "~/custom".to_string())]);
        assert_eq!(
            resolve_dsh_home(None, &env),
            resolve_path(home_dir().join("custom"))
        );
        assert_eq!(
            resolve_dsh_home(Some("/explicit"), &env),
            PathBuf::from("/explicit")
        );
    }

    #[test]
    fn tilde_expansion_supports_exact_prefixes_only() {
        assert_eq!(expand_home_path("~"), home_dir());
        assert_eq!(expand_home_path("~/x"), home_dir().join("x"));
        assert_eq!(expand_home_path("~other/x"), PathBuf::from("~other/x"));
    }

    #[test]
    fn categories_use_their_literal_names() {
        assert_eq!(DshHomeCategory::Config.as_str(), "config");
        assert_eq!(DshHomeCategory::Backup.as_str(), "backup");
    }

    #[test]
    fn canonicalizes_missing_suffix_through_existing_ancestor() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let root = std::env::temp_dir().join(format!("dsh-home-paths-{}", std::process::id()));
            dsh_prelude::tokio::fs::create_dir_all(&root).await.unwrap();
            let resolved = canonicalize_watch_path(root.join("missing").join("file"))
                .await
                .unwrap();
            assert!(resolved.ends_with(Path::new("missing").join("file")));
            let _ = dsh_prelude::tokio::fs::remove_dir_all(root).await;
        });
    }
}


/// Compatibility spelling used by the initially integrated launch glue.
pub fn resolve_dsh_home_with_env(value: Option<&str>) -> std::io::Result<std::path::PathBuf> {
    resolve_dsh_home_env(value)
}

/// Compatibility spelling used by the initially integrated launch glue.
pub fn resolve_agents_home_with_env(value: Option<&str>) -> std::io::Result<std::path::PathBuf> {
    resolve_agents_home_env(value)
}
