//! Shared filesystem path helpers for DeepSeek Harness user data.

use std::env;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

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
    if cfg!(windows) {
        if let Some(value) = env::var_os("USERPROFILE") {
            return PathBuf::from(value);
        }
        let drive = env::var_os("HOMEDRIVE").unwrap_or_default();
        let path = env::var_os("HOMEPATH").unwrap_or_default();
        if !drive.is_empty() && !path.is_empty() {
            let mut combined = OsString::from(drive);
            combined.push(path);
            return PathBuf::from(combined);
        }
    } else if let Some(value) = env::var_os("HOME") {
        return PathBuf::from(value);
    }
    PathBuf::from("/")
}

use std::ffi::OsString;

fn absolute(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if path.is_absolute() {
        normalize_path(path)
    } else {
        normalize_path(
            &env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("/"))
                .join(path),
        )
    }
}

/// Normalize `.` and `..` syntactically without requiring the path to exist.
fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            other => output.push(other.as_os_str()),
        }
    }
    if output.as_os_str().is_empty() {
        PathBuf::from(if cfg!(windows) { "." } else { "/" })
    } else {
        output
    }
}

fn join_segments(base: PathBuf, segments: &[&str]) -> PathBuf {
    let mut output = base;
    for segment in segments {
        if segment.is_empty() {
            continue;
        }
        // Node path.join treats slashes inside segments as separators instead
        // of resetting at every absolute-looking suffix on POSIX.
        for part in Path::new(segment).components() {
            if part.as_os_str() != OsStr::new("/") {
                output.push(part.as_os_str());
            }
        }
    }
    normalize_path(&output)
}

/// Give a native filesystem watcher one canonical spelling of a path, even
/// when its final components do not exist yet.
pub async fn canonicalize_watch_path(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let mut current = absolute(path.as_ref());
    let mut missing = Vec::new();
    loop {
        match dsh_prelude::tokio::fs::canonicalize(&current).await {
            Ok(canonical) => {
                if !missing.is_empty() {
                    let _directory = dsh_prelude::tokio::fs::read_dir(&canonical).await?;
                }
                let mut output = canonical;
                missing.reverse();
                for segment in missing {
                    output.push(segment);
                }
                return Ok(output);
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

/// Resolve the default shared agent configuration root using platform path rules.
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
    env_lookup: impl Fn(&str) -> Option<String>,
    env_name: &str,
    fallback: impl Fn() -> PathBuf,
) -> PathBuf {
    let from_env = env_lookup(env_name);
    let selected = configured
        .map(str::to_owned)
        .or_else(|| from_env.filter(|value| !value.trim().is_empty()))
        .map(|value| expand_home_path(&value))
        .unwrap_or_else(fallback);
    absolute(selected)
}

fn process_env_lookup(name: &str) -> Option<String> {
    env::var(name).ok()
}

/// Resolve the single-root DeepSeek Harness home.
///
/// Precedence, highest first: an explicit configured path, `$DSH_HOME`, then
/// `~/.dsh`. Empty environment overrides are treated as unset.
pub fn resolve_dsh_home(configured: Option<&str>) -> PathBuf {
    resolve_root(
        configured,
        process_env_lookup,
        DSH_HOME_ENV,
        default_dsh_home,
    )
}

/// Resolve the DeepSeek Harness home with an explicit environment map.
pub fn resolve_dsh_home_with_env(
    configured: Option<&str>,
    env_lookup: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    resolve_root(configured, env_lookup, DSH_HOME_ENV, default_dsh_home)
}

/// Resolve the shared agent configuration root.
pub fn resolve_agents_home(configured: Option<&str>) -> PathBuf {
    resolve_root(
        configured,
        process_env_lookup,
        AGENTS_HOME_ENV,
        default_agents_home,
    )
}

/// Resolve the shared agent configuration root with an explicit environment map.
pub fn resolve_agents_home_with_env(
    configured: Option<&str>,
    env_lookup: impl Fn(&str) -> Option<String>,
) -> PathBuf {
    resolve_root(configured, env_lookup, AGENTS_HOME_ENV, default_agents_home)
}

/// Join path segments onto the resolved DeepSeek Harness home.
pub fn dsh_home_path(segments: &[&str]) -> PathBuf {
    join_segments(resolve_dsh_home(None), segments)
}

/// Harness home category directory names, mirroring XDG kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DshHomeCategory {
    Config,
    Data,
    State,
    Cache,
    Backup,
}

impl DshHomeCategory {
    /// Directory name exactly as persisted on disk.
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

/// A category directory under an explicitly configured Harness home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DshPathLocation<'a> {
    pub category: DshHomeCategory,
    pub dsh_home: Option<&'a str>,
}

/// Join path segments onto one category directory of the Harness home without
/// creating it.
pub fn dsh_path(location: DshPathLocation<'_>, segments: &[&str]) -> PathBuf {
    let root = resolve_dsh_home(location.dsh_home).join(location.category.as_str());
    join_segments(root, segments)
}

/// Join path segments onto the resolved Harness home's `cache` directory.
pub fn dsh_cache_path(dsh_home: Option<&str>, segments: &[&str]) -> PathBuf {
    dsh_path(
        DshPathLocation {
            category: DshHomeCategory::Cache,
            dsh_home,
        },
        segments,
    )
}

fn root_display(
    resolved_root: &Path,
    default_root: &Path,
    default_label: &'static str,
    env_name: &'static str,
) -> String {
    if resolved_root == absolute(default_root) {
        default_label.to_owned()
    } else {
        format!("${env_name}")
    }
}

/// Describe a resolved harness home symbolically for user-facing display.
pub fn dsh_home_display(resolved_home: &Path) -> String {
    root_display(
        resolved_home,
        &default_dsh_home(),
        DEFAULT_DSH_HOME_DISPLAY,
        DSH_HOME_ENV,
    )
}

/// Describe a resolved shared agent configuration root symbolically for display.
pub fn agents_home_display(resolved_home: &Path) -> String {
    root_display(
        resolved_home,
        &default_agents_home(),
        DEFAULT_AGENTS_HOME_DISPLAY,
        AGENTS_HOME_ENV,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_resolution_matches_precedence() {
        let root =
            resolve_dsh_home_with_env(None, |name| (name == DSH_HOME_ENV).then(|| "  ".to_owned()));
        assert_eq!(root, absolute(default_dsh_home()));
        let configured = resolve_dsh_home_with_env(Some("~/custom"), |_| None);
        assert_eq!(configured, absolute(home_dir().join("custom")));
    }

    #[test]
    fn display_is_symbolic() {
        assert_eq!(dsh_home_display(&absolute(default_dsh_home())), "~/.dsh");
        assert_eq!(dsh_home_display(Path::new("/tmp/custom")), "$DSH_HOME");
    }

    #[test]
    fn category_paths_do_not_create_directories() {
        let path = dsh_path(
            DshPathLocation {
                category: DshHomeCategory::Cache,
                dsh_home: Some("/tmp/dsh-test-home"),
            },
            &["owner", "file.txt"],
        );
        assert_eq!(path, Path::new("/tmp/dsh-test-home/cache/owner/file.txt"));
    }
}
