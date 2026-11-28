//! Shared profile boot primitives: profile replacement, root config policy,
//! patch-stack ordering, user-agent identity, and startup lifetime facts.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Root config filename inside a profile directory.
pub const PROFILE_ROOT_FILENAME: &str = "cordis.yml";
/// Per-profile user patch filename.
pub const PROFILE_PATCH_FILENAME: &str = "cordis.patch.yml";
/// The empty root entry list every profile tree patches over.
pub const PROFILE_ROOT_CONFIG: &str = "# dsh profile root — an empty entry list. The tree is composed as patches:\n# each bundle in package.json's dsh.profile.bundles, then cordis.patch.yml, then any\n# --patch overlays. Edit cordis.patch.yml, not this file.\n[]\n";
/// Environment variable through which model providers see the booted profile.
pub const DSH_USER_AGENT_SUFFIX: &str = "DSH_USER_AGENT_SUFFIX";

/// One loaded profile patch layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileLayer {
    pub package_name: String,
    pub patch_path: PathBuf,
}

/// Profile facts loaded before runtime resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub dir: PathBuf,
    pub patch_path: PathBuf,
    pub layers: Vec<ProfileLayer>,
}

/// Immutable runtime resolution facade computed before plugin imports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeResolution {
    pub install_anchor: PathBuf,
    pub profile_dir: PathBuf,
}

/// Effective patch stack in application order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposedProfile {
    pub profile: Profile,
    pub resolution: RuntimeResolution,
    /// Absolute command-line overlay files in argv order.
    pub overlay_paths: Vec<PathBuf>,
}

/// Launcher facts published as `profileContext` before config rows mount.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeProfileContext {
    pub name: String,
    pub dir: PathBuf,
    pub patch_path: PathBuf,
    pub install_anchor: PathBuf,
    pub started_bundles: Vec<String>,
    pub cwd: PathBuf,
    pub home: PathBuf,
    pub overlay_paths: Vec<PathBuf>,
    pub telemetry_disabled_env: Option<String>,
}

/// Resolve `$DSH_HOME/profiles/<name>`.
pub fn resolve_profile_dir(name: &str, home: &Path) -> PathBuf {
    home.join("profiles").join(name)
}

/// Home-level patch outranking each per-profile layer.
pub fn home_patch_path(home: &Path) -> PathBuf {
    home.join(PROFILE_PATCH_FILENAME)
}

fn remove_dir_all_if_exists(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn write_profile_package(dir: &Path, bundles: &[String]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let bundles_json = dsh_prelude::serde_json::to_string(bundles)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let package = format!(
        "{{\n  \"private\": true,\n  \"dsh\": {{\n    \"profile\": {{\n      \"bundles\": {bundles_json}\n    }}\n  }}\n}}\n"
    );
    fs::write(dir.join("package.json"), package)?;
    fs::write(dir.join(PROFILE_PATCH_FILENAME), "[]\n")?;
    fs::write(dir.join(PROFILE_ROOT_FILENAME), PROFILE_ROOT_CONFIG)
}

/// Create one fresh profile directory. Existing content is not overwritten.
pub fn init_profile(dir: &Path, bundles: &[String]) -> io::Result<()> {
    if dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("profile directory already exists: {}", dir.display()),
        ));
    }
    write_profile_package(dir, bundles)
}

/// Errors from atomic profile replacement.
#[derive(Debug)]
pub enum ReplaceProfileError {
    UnknownTemplate {
        template: String,
        expected: Vec<String>,
    },
    ReservedTarget {
        name: String,
        shipped: String,
    },
    Concurrent {
        name: String,
        dir: PathBuf,
    },
    Io(io::Error),
}

impl std::fmt::Display for ReplaceProfileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownTemplate { template, expected } => write!(
                formatter,
                "dsh: unknown default profile {}; expected one of {}",
                dsh_prelude::serde_json::to_string(template).unwrap_or_else(|_| template.clone()),
                expected
                    .iter()
                    .map(|value| dsh_prelude::serde_json::to_string(value)
                        .unwrap_or_else(|_| value.clone()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::ReservedTarget { name, shipped } => write!(
                formatter,
                "dsh: profile {} names shipped profile {} and cannot be a custom profile target; omit --from-default-profile to use it",
                dsh_prelude::serde_json::to_string(name).unwrap_or_else(|_| name.clone()),
                dsh_prelude::serde_json::to_string(shipped).unwrap_or_else(|_| shipped.clone())
            ),
            Self::Concurrent { name, dir } => write!(
                formatter,
                "dsh: profile {} was recreated concurrently at {}",
                dsh_prelude::serde_json::to_string(name).unwrap_or_else(|_| name.clone()),
                dir.display()
            ),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}
impl std::error::Error for ReplaceProfileError {}

impl From<io::Error> for ReplaceProfileError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Replace a custom profile with a fresh copy of a shipped template.
///
/// The new profile is assembled beside the target and moved into place before
/// the previous directory is deleted. Failed replacement attempts restore the
/// previous directory when possible; concurrent winners are detected after the
/// second rename exactly as on the TypeScript/Windows path.
pub fn initialize_profile_from_default(
    name: &str,
    from_default_profile: &str,
    home: &Path,
    templates: &[(String, Vec<String>)],
) -> Result<(), ReplaceProfileError> {
    let Some((_, bundles)) = templates
        .iter()
        .find(|(template, _)| template == from_default_profile)
    else {
        let mut expected = templates
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        expected.sort();
        return Err(ReplaceProfileError::UnknownTemplate {
            template: from_default_profile.to_owned(),
            expected,
        });
    };
    if let Some((shipped, _)) = templates
        .iter()
        .find(|(template, _)| template.eq_ignore_ascii_case(name))
    {
        return Err(ReplaceProfileError::ReservedTarget {
            name: name.to_owned(),
            shipped: shipped.clone(),
        });
    }

    let dir = resolve_profile_dir(name, home);
    let parent = dir.parent().unwrap_or(home);
    fs::create_dir_all(parent)?;
    let staging = parent.join(format!(
        ".{}.staging-{}-{}",
        name,
        std::process::id(),
        dsh_prelude::uuid::Uuid::new_v4().simple()
    ));
    let previous = staging.join("previous");
    let fresh = staging.join("new").join(name);
    fs::create_dir_all(fresh.parent().unwrap_or(&staging))?;

    let result = (|| -> Result<(), ReplaceProfileError> {
        write_profile_package(&fresh, bundles)?;
        let mut moved = false;
        match fs::rename(&dir, &previous) {
            Ok(()) => moved = true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        match fs::rename(&fresh, &dir) {
            Ok(()) => Ok(()),
            Err(error) => {
                if dir.exists() {
                    let _ = remove_dir_all_if_exists(&previous);
                    return Err(ReplaceProfileError::Concurrent {
                        name: name.to_owned(),
                        dir: dir.clone(),
                    });
                }
                if moved {
                    fs::rename(&previous, &dir)?;
                }
                Err(error.into())
            }
        }
    })();

    if result.is_ok() {
        // The previous tree is obsolete only after the fresh target is in place.
        let _ = remove_dir_all_if_exists(&previous);
    }
    if result.is_err() && !previous.exists() {
        let _ = remove_dir_all_if_exists(&staging);
    }
    if result.is_ok() {
        let _ = remove_dir_all_if_exists(&staging);
    }
    result
}

/// Rewrite the empty root config. This is unconditional because Loader tree
/// write-back must never bake composed patch rows into the root file.
pub fn rewrite_profile_root(profile_dir: &Path) -> io::Result<()> {
    fs::write(profile_dir.join(PROFILE_ROOT_FILENAME), PROFILE_ROOT_CONFIG)
}

/// Compose overlay paths in argv order, absolutized against `cwd`.
pub fn compose_overlay_paths(cwd: &Path, patch_files: &[String]) -> Vec<PathBuf> {
    patch_files
        .iter()
        .map(|file| {
            let path = PathBuf::from(file);
            if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            }
        })
        .collect()
}

/// Render a profile name as an RFC 9110 `User-Agent` product version. Bytes
/// outside `tchar`, and `%`, are percent-encoded uppercase hex.
pub fn user_agent_profile(name: &str) -> String {
    fn tchar(byte: u8) -> bool {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
            )
    }
    let mut output = String::new();
    for byte in name.as_bytes() {
        if tchar(*byte) && *byte != b'%' && *byte != b'(' && *byte != b')' {
            output.push(*byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

/// Environment assignment applied before any provider can issue a request.
pub fn user_agent_suffix_assignment(profile: &str) -> (String, String) {
    (
        DSH_USER_AGENT_SUFFIX.to_owned(),
        format!("dsh-profile/{}", user_agent_profile(profile)),
    )
}

/// Assemble the immutable context object published before entries mount.
pub fn native_profile_context(
    name: &str,
    profile: &Profile,
    install_anchor: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
    overlay_paths: Vec<PathBuf>,
    telemetry_disabled_env: Option<String>,
) -> NativeProfileContext {
    NativeProfileContext {
        name: name.to_owned(),
        dir: profile.dir.clone(),
        patch_path: profile.patch_path.clone(),
        install_anchor,
        started_bundles: profile
            .layers
            .iter()
            .map(|layer| layer.package_name.clone())
            .collect(),
        cwd,
        home,
        overlay_paths,
        telemetry_disabled_env,
    }
}

/// Layer ordering labels used by YAML and schema dumps.
pub fn dump_layer_order(default_only: bool) -> Vec<&'static str> {
    let mut order = vec!["bundle layers"];
    if !default_only {
        order.extend(["profile layer", "home layer", "--patch overlays"]);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_encoding_matches_tchar_rules() {
        assert_eq!(user_agent_profile("web"), "web");
        assert_eq!(user_agent_profile("my profile/x%"), "my%20profile%2Fx%25");
        assert_eq!(user_agent_profile("(x)"), "%28x%29");
    }

    #[test]
    fn overlay_paths_are_absolutized_in_order() {
        let paths = compose_overlay_paths(Path::new("/work"), &["a.yml".into(), "/x.yml".into()]);
        assert_eq!(
            paths,
            [PathBuf::from("/work/a.yml"), PathBuf::from("/x.yml")]
        );
    }
}
