//! Reading pnpm install specs before pnpm sees them.
//!
//! The parser mirrors pnpm's registry/path/git/tarball forms exactly enough for
//! the manager's preflight decisions. It deliberately does not delegate package
//! validation to URL parsing alone: npm package names, shorthand hosts, scp-like
//! Git addresses, and pnpm's fragment parameters all have their own rules.

use regex::Regex;
use std::path::{Component, Path, PathBuf};
use url::Url;

/// One spec read into its form and the parts an inspection needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedInstallSpec {
    Registry {
        spec: String,
        name: String,
        range: Option<String>,
    },
    Path {
        spec: String,
        path: String,
    },
    Tarball {
        spec: String,
        path: Option<String>,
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

/// A spec neither pnpm nor the registry would take.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("plugin-manager: {reason}: {spec}")]
pub struct InvalidInstallSpecError {
    pub spec: String,
    pub reason: String,
}

impl InvalidInstallSpecError {
    pub fn new(spec: &str, reason: &str) -> Self {
        Self {
            spec: spec.into(),
            reason: reason.into(),
        }
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

fn invalid(spec: &str, reason: &str) -> InvalidInstallSpecError {
    InvalidInstallSpecError::new(spec, reason)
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

fn url_host_with_port(url: &Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    }
}

/// The host a git spec is cloned from: shorthand host, scp-like user@host, or URL host with port.
fn git_host(spec: &str) -> String {
    if let Some(captures) = re(r"(?i)^([a-z]+):").captures(spec) {
        if let Some(host) = shorthand_host(&captures[1]) {
            return host.into();
        }
    }
    if let Some(captures) = re(r"(?i)^git@([^:]+):").captures(spec) {
        return captures[1].to_ascii_lowercase();
    }
    let without_git_plus = re(r"(?i)^git\+").replace(spec, "");
    Url::parse(&without_git_plus)
        .map(|url| url_host_with_port(&url))
        .unwrap_or_default()
}

fn is_git_spec(spec: &str) -> bool {
    re(r"(?i)^(?:github|gitlab|bitbucket|gist):").is_match(spec)
        || re(r"(?i)^git(?:\+[a-z]+)?://|^git@[^:]+:").is_match(spec)
        || re(r"(?i)^https?://[^/]+/[^/]+/[^/#]+(?:\.git)?(?:#.*)?$").is_match(spec)
}

fn is_http_spec(spec: &str) -> bool {
    re(r"(?i)^https?://").is_match(spec)
}

/// Read a spec into its form. Local paths must be absolute.
pub fn parse_install_spec(raw: &str) -> Result<ParsedInstallSpec, InvalidInstallSpecError> {
    let spec = raw.trim();
    if spec.is_empty() {
        return Err(invalid(spec, "the package spec must not be empty"));
    }
    let path_text = spec
        .strip_prefix("file:")
        .or_else(|| spec.strip_prefix("link:"))
        .unwrap_or(spec);
    let path_is_absolute = Path::new(path_text).is_absolute();
    if path_text != spec || path_is_absolute {
        if !path_is_absolute {
            return Err(invalid(spec, "a local path must be absolute"));
        }
        return Ok(if tarball_spec(path_text) {
            ParsedInstallSpec::Tarball {
                spec: spec.into(),
                path: Some(path_text.into()),
                host: None,
            }
        } else {
            ParsedInstallSpec::Path {
                spec: spec.into(),
                path: path_text.into(),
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
    if is_http_spec(spec) {
        if tarball_spec(spec) {
            let host = Url::parse(spec).ok().map(|url| url_host_with_port(&url));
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
        .map(|(index, _)| index)
        .find(|index| *index >= 1);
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

fn replace_shorthand(location: &str) -> String {
    if let Some(captures) = re(r"(?i)^(github|gitlab|bitbucket|gist):").captures(location) {
        if let Some(host) = shorthand_host(&captures[1]) {
            return format!("{host}/{}", &location[captures[0].len()..]);
        }
    }
    location.to_owned()
}

fn normalize_git_location(spec: &str, hash: usize) -> String {
    let mut location = replace_shorthand(&spec[..hash]);
    location = re(r"(?i)^git\+").replace(&location, "").into_owned();
    location = re(r"(?i)^[a-z][a-z0-9+.-]*://")
        .replace(&location, "")
        .into_owned();
    location = re(r"^[^@/]+@").replace(&location, "").into_owned();
    let current = location.clone();
    if let Some(captures) = re(r"^([^/:]+):(\D.*)$").captures(&current) {
        location = format!("{}/{}", &captures[1], &captures[2]);
    }
    while location.ends_with('/') {
        location.pop();
    }
    location = re(r"(?i)\.git$").replace(&location, "").into_owned();
    if let Some((host, rest)) = location.split_once('/') {
        format!("{}/{rest}", host.to_ascii_lowercase())
    } else {
        location.to_ascii_lowercase()
    }
}

/// Where a Git spec pinned to one full commit installs from.
///
/// The origin lower-cases only the host, removes transport, user and `.git`,
/// and appends `#` plus the optional `path:` directory. Repeated fragment
/// parameters or a non-SHA-1 commit name no single origin.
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
        .map(|path| path[5..].trim_matches('/'))
        .unwrap_or("");
    let location = normalize_git_location(&spec, hash);
    Some(format!("{location}#{path}"))
}

fn non_registry_value(recorded: &str) -> bool {
    let lower = recorded.to_ascii_lowercase();
    let aliased_registry = lower.starts_with("npm:")
        || lower.starts_with("jsr:")
        || lower.starts_with("workspace:")
        || lower.starts_with("catalog:");
    (!aliased_registry && re(r"(?i)^[a-z][a-z0-9+.-]*:").is_match(recorded))
        || re(r"(?i)^[^@/:\s]+@[^:/\s]+:").is_match(recorded)
}

/// The user information of an http(s) URL, up to the last `@` before the path.
pub fn strip_http_user_info(spec: &str) -> String {
    re(r"(?i)^((?:git\+)?https?://)[^/]*@")
        .replace(spec, "$1")
        .into_owned()
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn resolve_lexical(base: &Path, path: &str) -> PathBuf {
    let raw = Path::new(path);
    let mut resolved = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        base.join(raw)
    };
    let mut normalized = PathBuf::new();
    for component in resolved.components() {
        match component {
            Component::ParentDir => {
                normalized.pop();
            }
            Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    resolved = normalized;
    resolved
}

/// The spec `pnpm add` accepts for a dependency value recorded in a profile manifest.
///
/// Non-registry values remain as recorded except http(s) user information;
/// local paths become absolute; registry ranges follow the dependency name.
/// Aliased non-registry values are prefixed by the dependency key.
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
            let suffix = if path == "~" { "" } else { &path[1..] };
            path = format!("{}{}", home_dir().display(), suffix);
        }
        let absolute = resolve_lexical(profile_dir, &path);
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
    fn git_hosts_include_scp_shorthand_and_port() {
        let cases = [
            ("github:someone/dsh-plugin", "github.com"),
            ("git+ssh://git@github.com/a/b.git", "github.com"),
            ("git://host/a/b", "host"),
            ("git@github.com:a/b.git", "github.com"),
            ("https://github.com/a/b", "github.com"),
            (
                "git+https://Git.Example.com:8443/a/b.git",
                "git.example.com:8443",
            ),
        ];
        for (spec, host) in cases {
            let parsed = parse_install_spec(spec).unwrap();
            assert!(
                matches!(parsed, ParsedInstallSpec::Git { host: ref found, .. } if found == host)
            );
        }
    }

    #[test]
    fn pinned_origin_normalizes_transports() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        for spec in [
            format!("git+https://GitLab.Example.com/g/plugins.git#{commit}&path:/packages/a"),
            format!(
                "git+ssh://git@gitlab.example.com/g/plugins.git#path:/packages/a/&{}",
                commit.to_uppercase()
            ),
            format!("git@gitlab.example.com:g/plugins.git/#{commit}&path:packages/a"),
        ] {
            assert_eq!(
                pinned_git_origin(&spec).as_deref(),
                Some("gitlab.example.com/g/plugins#packages/a")
            );
        }
        assert_eq!(
            pinned_git_origin(&format!("git+ssh://git@host:2222/a/b.git#{commit}")).as_deref(),
            Some("host:2222/a/b#")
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
        assert_eq!(
            dependency_spec("x", "git@example.com:org/repo.git", Path::new("/p"), None),
            "git@example.com:org/repo.git"
        );
    }
}
