//! Reading pnpm install specs before pnpm sees them.

use regex::Regex;
use std::path::{Path, PathBuf};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedInstallSpec {
    Registry {
        spec: String,
        name: String,
        range: Option<String>,
    },
    Path {
        spec: String,
        path: PathBuf,
    },
    Tarball {
        spec: String,
        path: Option<PathBuf>,
        host: Option<String>,
    },
    Git {
        spec: String,
        host: String,
    },
}

impl ParsedInstallSpec {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Registry { .. } => "registry",
            Self::Path { .. } => "path",
            Self::Tarball { .. } => "tarball",
            Self::Git { .. } => "git",
        }
    }
    pub fn spec(&self) -> &str {
        match self {
            Self::Registry { spec, .. }
            | Self::Path { spec, .. }
            | Self::Tarball { spec, .. }
            | Self::Git { spec, .. } => spec,
        }
    }
    pub fn host(&self) -> Option<&str> {
        match self {
            Self::Tarball { host, .. } => host.as_deref(),
            Self::Git { host, .. } => Some(host),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("plugin-manager: {reason}: {spec}")]
pub struct InvalidInstallSpecError {
    pub spec: String,
    pub reason: String,
}

fn invalid(spec: &str, reason: &str) -> InvalidInstallSpecError {
    InvalidInstallSpecError {
        spec: spec.into(),
        reason: reason.into(),
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

fn tarball_spec(text: &str) -> bool {
    re(r"(?i)\.(?:tgz|tar\.gz)(?:#.*)?$").is_match(text)
}

fn valid_package_name(name: &str) -> bool {
    name.len() <= 214 && re(r"^(?:@[a-z0-9][a-z0-9._~-]*/)?[a-z0-9][a-z0-9._~-]*$").is_match(name)
}

fn shorthand_host(prefix: &str) -> Option<&'static str> {
    match prefix.to_ascii_lowercase().as_str() {
        "github" => Some("github.com"),
        "gitlab" => Some("gitlab.com"),
        "bitbucket" => Some("bitbucket.org"),
        "gist" => Some("gist.github.com"),
        _ => None,
    }
}

fn git_host(spec: &str) -> String {
    if let Some(captures) = re(r"(?i)^([a-z]+):").captures(spec) {
        if let Some(host) = shorthand_host(&captures[1]) {
            return host.into();
        }
    }
    if let Some(captures) = re(r"(?i)^git@([^:]+):").captures(spec) {
        return captures[1].to_ascii_lowercase();
    }
    Url::parse(&spec.replacen("git+", "", 1))
        .map(|url| url.host_str().map(str::to_owned).unwrap_or_default())
        .unwrap_or_default()
}

fn is_git_spec(spec: &str) -> bool {
    re(r"(?i)^(?:github|gitlab|bitbucket|gist):").is_match(spec)
        || re(r"(?i)^git(?:\+[a-z]+)?://|^git@[^:]+:").is_match(spec)
        || re(r"(?i)^https?://[^/]+/[^/]+/[^/#]+(?:\.git)?(?:#.*)?$").is_match(spec)
}

/// Read a spec into its pnpm form. Local paths must be absolute.
pub fn parse_install_spec(raw: &str) -> Result<ParsedInstallSpec, InvalidInstallSpecError> {
    let spec = raw.trim();
    if spec.is_empty() {
        return Err(invalid(spec, "the package spec must not be empty"));
    }
    let path_text = spec
        .strip_prefix("file:")
        .or_else(|| spec.strip_prefix("link:"))
        .unwrap_or(spec);
    let path = Path::new(path_text);
    if path_text != spec || path.is_absolute() {
        if !path.is_absolute() {
            return Err(invalid(spec, "a local path must be absolute"));
        }
        return Ok(if tarball_spec(path_text) {
            ParsedInstallSpec::Tarball {
                spec: spec.into(),
                path: Some(path.to_path_buf()),
                host: None,
            }
        } else {
            ParsedInstallSpec::Path {
                spec: spec.into(),
                path: path.to_path_buf(),
            }
        });
    }
    if re(r"^\.{1,2}(?:[\\/]|$)").is_match(spec) {
        return Err(invalid(spec, "a local path must be absolute"));
    }
    let git = is_git_spec(spec);
    if git && !tarball_spec(spec) {
        return Ok(ParsedInstallSpec::Git {
            spec: spec.into(),
            host: git_host(spec),
        });
    }
    if spec.starts_with("http://") || spec.starts_with("https://") {
        if tarball_spec(spec) {
            let host = Url::parse(spec)
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned));
            return Ok(ParsedInstallSpec::Tarball {
                spec: spec.into(),
                path: None,
                host,
            });
        }
        return Err(invalid(
            spec,
            "a URL must point at a git repository or a tarball",
        ));
    }
    let at = spec
        .char_indices()
        .filter(|&(_, c)| c == '@')
        .map(|(i, _)| i)
        .find(|i| *i > 0);
    let (name, range) = match at {
        Some(at) => (&spec[..at], Some(&spec[at + 1..])),
        None => (spec, None),
    };
    if !valid_package_name(name) {
        return Err(invalid(spec, "not a package name the registry accepts"));
    }
    if range == Some("") {
        return Err(invalid(spec, "a version after @ must not be empty"));
    }
    Ok(ParsedInstallSpec::Registry {
        spec: spec.into(),
        name: name.into(),
        range: range.map(str::to_owned),
    })
}

/// Where a Git spec pinned to one full commit installs from.
pub fn pinned_git_origin(spec: &str) -> Option<String> {
    let parsed = parse_install_spec(spec).ok()?;
    let ParsedInstallSpec::Git { spec, .. } = parsed else {
        return None;
    };
    let hash = spec.find('#')?;
    let parameters: Vec<&str> = spec[hash + 1..].split('&').collect();
    let paths: Vec<&str> = parameters
        .iter()
        .copied()
        .filter(|part| part.starts_with("path:"))
        .collect();
    let others: Vec<&str> = parameters
        .iter()
        .copied()
        .filter(|part| !part.starts_with("path:"))
        .collect();
    if paths.len() > 1 || others.len() != 1 || !re(r"(?i)^[0-9a-f]{40}$").is_match(others[0]) {
        return None;
    }
    let path = paths
        .first()
        .map(|p| p[5..].trim_matches('/'))
        .unwrap_or("");
    let mut location = spec[..hash].to_owned();
    if let Some(captures) = re(r"(?i)^(github|gitlab|bitbucket|gist):").captures(&location.clone())
    {
        if let Some(host) = shorthand_host(&captures[1]) {
            location = format!("{host}/{}", &location[captures[0].len()..]);
        }
    }
    location = re(r"(?i)^git\+").replace(&location, "").into_owned();
    location = re(r"(?i)^[a-z][a-z0-9+.-]*://")
        .replace(&location, "")
        .into_owned();
    location = re(r"^[^@/]+@").replace(&location, "").into_owned();
    if let Some(colon) = location.find(':') {
        let after = &location[colon + 1..];
        if !after.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            location = format!("{}/{}", &location[..colon], after);
        }
    }
    while location.ends_with('/') {
        location.pop();
    }
    location = re(r"(?i)\.git$").replace(&location, "").into_owned();
    if let Some((host, rest)) = location.split_once('/') {
        location = format!("{}/{rest}", host.to_ascii_lowercase());
    } else {
        location = location.to_ascii_lowercase();
    }
    Some(format!("{location}#{path}"))
}

fn non_registry_value(recorded: &str) -> bool {
    let lower = recorded.to_ascii_lowercase();
    if lower.starts_with("npm:")
        || lower.starts_with("jsr:")
        || lower.starts_with("workspace:")
        || lower.starts_with("catalog:")
    {
        return false;
    }
    if re(r"(?i)^[a-z][a-z0-9+.-]*:").is_match(&lower) {
        return true;
    }
    recorded.split_once('@').is_some_and(|(name, rest)| {
        !name.is_empty()
            && !name.contains(['/', ':', ' ', '\t'])
            && rest.contains(':')
            && !rest.starts_with('/')
    })
}

fn strip_http_user_info(spec: &str) -> String {
    re(r"(?i)^((?:git\+)?https?://)[^/]*@")
        .replace(spec, "$1")
        .into_owned()
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The spec `pnpm add` accepts for a dependency value recorded in a profile manifest.
pub fn dependency_spec(
    name: &str,
    recorded: &str,
    profile_dir: &Path,
    package_name: Option<&str>,
) -> String {
    let package_name = package_name.unwrap_or(name);
    let spec = if let Some(local) = re(r"(?s)^(file|link):(.*)$").captures(recorded) {
        let mut path = local[2].to_owned();
        if path == "~" || path.starts_with("~/") || path.starts_with("~\\") {
            path = home_dir().join(&path[2..]).display().to_string();
        }
        let joined = Path::new(&path);
        let mut absolute = if joined.is_absolute() {
            joined.to_path_buf()
        } else {
            profile_dir.join(joined)
        };
        let mut normalized = std::path::PathBuf::new();
        for component in absolute.components() {
            match component {
                std::path::Component::ParentDir => {
                    normalized.pop();
                }
                std::path::Component::CurDir => {}
                other => normalized.push(other.as_os_str()),
            }
        }
        absolute = normalized;
        format!("{}:{}", &local[1], absolute.display())
    } else if non_registry_value(recorded) {
        strip_http_user_info(recorded)
    } else {
        return format!("{name}@{recorded}");
    };
    if package_name == name {
        spec
    } else {
        format!("{name}@{spec}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_registry_names_and_ranges() {
        let parsed = parse_install_spec("@scope/name@^1.0.0").unwrap();
        assert!(
            matches!(parsed, ParsedInstallSpec::Registry { ref name, ref range, .. } if name == "@scope/name" && range.as_deref() == Some("^1.0.0"))
        );
        assert!(parse_install_spec("Name").is_err());
        assert!(parse_install_spec("name@").is_err());
        assert!(parse_install_spec("./x").is_err());
    }

    #[test]
    fn pinned_origin_normalizes_transports() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let https = format!("git+https://github.com/Owner/Repo.git#{commit}&path:/packages/x");
        assert_eq!(
            pinned_git_origin(&https).as_deref(),
            Some("github.com/Owner/Repo#packages/x")
        );
        assert_eq!(pinned_git_origin("github:owner/repo#abc"), None);
    }

    #[test]
    fn dependency_specs_strip_credentials_and_anchor_paths() {
        assert_eq!(dependency_spec("x", "^1", Path::new("/p"), None), "x@^1");
        assert_eq!(
            dependency_spec("x", "file:../x", Path::new("/p"), None),
            "file:/x"
        );
        assert_eq!(
            dependency_spec("x", "https://user:pw@host/x.tgz", Path::new("/p"), None),
            "https://host/x.tgz"
        );
        assert_eq!(
            dependency_spec("alias", "^1", Path::new("/p"), Some("real")),
            "alias@^1"
        );
    }
}
