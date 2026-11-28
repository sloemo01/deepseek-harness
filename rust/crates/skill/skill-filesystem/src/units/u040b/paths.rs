//! Path normalization and watcher-anchor resolution ported from the filesystem provider.

use std::env;
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

use dsh_prelude::tokio;

use crate::units::u040b::model::{Result, SkillFilesystemError};

/// Normalize `.` and `..` lexically and make the path absolute without requiring it to exist.
pub fn resolve_path(path: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    let base = if path.is_absolute() {
        PathBuf::new()
    } else {
        env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };
    let mut out = base;
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::RootDir | Component::Prefix(_) => {
                out.push(component.as_os_str());
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

fn os_home() -> PathBuf {
    if let Some(home) = env::var_os("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home);
        }
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        if !home.is_empty() {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(".")
}

/// Expand the supported tilde prefixes exactly as the home-path service does.
pub fn expand_home_path(path: &str) -> PathBuf {
    if path == "~" {
        return os_home();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return os_home().join(rest);
    }
    if let Some(rest) = path.strip_prefix("~\\") {
        return os_home().join(rest);
    }
    PathBuf::from(path)
}

fn resolve_root(configured: Option<&str>, env_name: &str, fallback_dir: &str) -> PathBuf {
    let selected = configured.map(str::to_owned).or_else(|| {
        env::var(env_name)
            .ok()
            .filter(|value| !value.trim().is_empty())
    });
    let selected =
        selected.unwrap_or_else(|| os_home().join(fallback_dir).to_string_lossy().into_owned());
    resolve_path(expand_home_path(&selected))
}

/// Resolve the harness home with explicit path, `$DSH_HOME`, then `~/.dsh` precedence.
pub fn resolve_dsh_home(configured: Option<&str>) -> PathBuf {
    resolve_root(configured, "DSH_HOME", ".dsh")
}

/// Resolve the shared agent home with explicit path, `$DSH_AGENTS_HOME`, then `~/.agents`.
pub fn resolve_agents_home(configured: Option<&str>) -> PathBuf {
    resolve_root(configured, "DSH_AGENTS_HOME", ".agents")
}

/// Give a watcher one canonical spelling even when the final path is absent.
pub async fn canonicalize_watch_path(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    let mut current = resolve_path(path);
    let mut missing = Vec::<std::ffi::OsString>::new();
    loop {
        match tokio::fs::canonicalize(&current).await {
            Ok(canonical) => {
                if !missing.is_empty() {
                    let metadata = tokio::fs::metadata(&canonical).await?;
                    if !metadata.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::NotADirectory,
                            format!("{} is not a directory", canonical.display()),
                        ));
                    }
                }
                let mut out = canonical;
                for part in missing.iter().rev() {
                    out.push(part);
                }
                return Ok(out);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(parent) = current.parent().map(Path::to_path_buf) else {
                    return Err(error);
                };
                if parent == current {
                    return Err(error);
                }
                missing.push(
                    current
                        .file_name()
                        .unwrap_or_else(|| OsStr::new(""))
                        .to_os_string(),
                );
                current = parent;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Whether the error represents path absence in Node's watcher-contract terms.
pub fn is_absent_io_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Whether a service error represents confirmed skill-path absence.
pub fn is_absent_skill_path_code(code: Option<&str>) -> bool {
    matches!(
        code,
        Some("ENOENT" | "ENOTDIR" | "FS_NOT_FOUND" | "FS_NOT_DIRECTORY")
    )
}

/// Watcher anchor mode selected from the deepest existing root ancestor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RootWatchMode {
    Root { anchor: PathBuf },
    Ancestor { anchor: PathBuf, next_path: PathBuf },
}

impl RootWatchMode {
    pub fn anchor(&self) -> &Path {
        match self {
            Self::Root { anchor } | Self::Ancestor { anchor, .. } => anchor,
        }
    }
}

/// Resolve the stable watcher mode for a root that may not exist yet.
pub async fn resolve_root_watch_mode(
    root: impl AsRef<Path>,
    follow_symlinks: bool,
) -> Result<RootWatchMode> {
    let root = resolve_path(root);
    let mut candidate = root.clone();
    loop {
        match tokio::fs::metadata(&candidate).await {
            Ok(info) if info.is_dir() => {
                let preserve_root_link = candidate == root
                    && !follow_symlinks
                    && tokio::fs::symlink_metadata(&candidate)
                        .await
                        .map(|info| info.file_type().is_symlink())
                        .unwrap_or(false);
                let anchor = if preserve_root_link {
                    resolve_path(&candidate)
                } else {
                    canonicalize_watch_path(&candidate).await.map_err(|error| {
                        SkillFilesystemError::new(format!(
                            "failed to canonicalize watch path {}: {error}",
                            candidate.display()
                        ))
                    })?
                };
                if candidate == root {
                    return Ok(RootWatchMode::Root { anchor });
                }
                let relative = root.strip_prefix(&candidate).map_err(|_| {
                    SkillFilesystemError::new(format!(
                        "failed to relate {} to {}",
                        root.display(),
                        candidate.display()
                    ))
                })?;
                let first = relative
                    .components()
                    .next()
                    .map(|component| component.as_os_str());
                let Some(first) = first else {
                    return Ok(RootWatchMode::Root { anchor });
                };
                return Ok(RootWatchMode::Ancestor {
                    next_path: anchor.join(first),
                    anchor,
                });
            }
            Ok(_) => {}
            Err(error) => {
                if !is_absent_io_error(&error) {
                    return Err(SkillFilesystemError::new(format!(
                        "failed to inspect watch root {}: {error}",
                        candidate.display()
                    )));
                }
            }
        }
        let Some(parent) = candidate.parent().map(Path::to_path_buf) else {
            return Ok(RootWatchMode::Ancestor {
                anchor: candidate.clone(),
                next_path: root,
            });
        };
        if parent == candidate {
            return Ok(RootWatchMode::Ancestor {
                anchor: candidate,
                next_path: root,
            });
        }
        candidate = parent;
    }
}

pub fn same_watch_mode(left: &RootWatchMode, right: &RootWatchMode) -> bool {
    left == right
}

/// Split `path` into root-relative segments when it is lexically contained by `root`.
pub fn contained_segments(root: impl AsRef<Path>, path: impl AsRef<Path>) -> Option<Vec<String>> {
    let root = resolve_path(root);
    let path = resolve_path(path);
    if root == path {
        return Some(Vec::new());
    }
    let relative = path.strip_prefix(root).ok()?;
    Some(
        relative
            .components()
            .filter_map(|component| match component {
                Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect(),
    )
}
