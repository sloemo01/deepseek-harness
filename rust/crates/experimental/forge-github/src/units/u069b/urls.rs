//! GitHub remote URL and pull request URL parsing, and validation of the
//! parts inlined into requests.

use dsh_experimental_forge::units::u075a::{
    ChangeRequestRef, ForgeFailure, ForgeFailureCode, ForgeRepository,
};

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Host, owner, and repository name addressed by a URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubLocation {
    /// Lowercase host name.
    pub host: String,
    /// Owner as the URL spells it.
    pub owner: String,
    /// Repository name without a `.git` suffix.
    pub name: String,
}

/// Check one owner or repository name segment.
pub fn is_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn invalid_repository(repository: &ForgeRepository) -> ForgeFailure {
    ForgeFailure::new(
        ForgeFailureCode::Unavailable,
        format!(
            "forge-github: invalid repository {:?}",
            repository.full_name()
        ),
    )
}

/// Validate a pull request before owner, name, and number are inlined into a
/// GraphQL document, a `gh` argument, or an API path.
pub fn checked_repository(reference: &ChangeRequestRef) -> Result<ForgeRepository, ForgeFailure> {
    let repository = &reference.repository;
    if !is_segment(&repository.owner) || !is_segment(&repository.name) {
        return Err(invalid_repository(repository));
    }
    if reference.number == 0 || reference.number > MAX_SAFE_INTEGER {
        return Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            format!(
                "forge-github: invalid pull request number {}",
                reference.number
            ),
        ));
    }
    Ok(repository.clone())
}

/// Whether a value is a full commit object name that can be inlined.
pub fn is_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn strip_git_suffix(path: &str) -> &str {
    let without_slashes = path.trim_end_matches('/');
    if without_slashes.len() >= 4
        && without_slashes[without_slashes.len() - 4..].eq_ignore_ascii_case(".git")
    {
        &without_slashes[..without_slashes.len() - 4]
    } else {
        without_slashes
    }
}

fn location(host: &str, path: &str) -> Option<GitHubLocation> {
    let clean = strip_git_suffix(path);
    let parts: Vec<&str> = clean.split('/').collect();
    if parts.len() != 2 || !is_segment(parts[0]) || !is_segment(parts[1]) {
        return None;
    }
    Some(GitHubLocation {
        host: host.to_ascii_lowercase(),
        owner: parts[0].to_owned(),
        name: parts[1].to_owned(),
    })
}

/// Parse a Git remote URL. HTTP(S) ports belong to the host identity; SSH and
/// Git transport ports do not.
pub fn parse_remote_url(url: &str) -> Option<GitHubLocation> {
    let trimmed = url.trim();
    let http = regex::Regex::new(r"(?i)^https?://(?:[^@/]+@)?([^/:]+(?::[0-9]+)?)/(.+)$")
        .expect("HTTP remote regex is valid");
    let ssh = regex::Regex::new(r"(?i)^(?:ssh|git)://(?:[^@/]+@)?([^/:]+)(?::[0-9]+)?/(.+)$")
        .expect("SSH remote regex is valid");
    let scp_expression =
        regex::Regex::new(r"^(?:[^@/:]+@)?([^/:]+):(.+)$").expect("scp remote regex is valid");
    let scheme = http.captures(trimmed).or_else(|| ssh.captures(trimmed));
    let captures = scheme.or_else(|| {
        scp_expression.captures(trimmed).filter(|captures| {
            !captures
                .get(2)
                .is_some_and(|path| path.as_str().starts_with("//"))
        })
    })?;
    let host = captures.get(1)?.as_str();
    let path = captures.get(2)?.as_str();
    location(host, path)
}

/// Parse a pull request web URL such as
/// `https://github.com/owner/name/pull/12/files`.
pub fn parse_pull_request_url(url: &str) -> Option<(GitHubLocation, u64)> {
    let expression =
        regex::Regex::new(r"(?i)^https?://([^/]+)/([^/]+)/([^/]+)/pull/([0-9]+)(?:[/?#].*)?$")
            .expect("pull request URL regex is valid");
    let captures = expression.captures(url.trim())?;
    let host = captures.get(1)?.as_str();
    let owner = captures.get(2)?.as_str();
    let name = captures.get(3)?.as_str();
    let digits = captures.get(4)?.as_str();
    let number = digits.parse::<u64>().ok()?;
    if number == 0 || number > MAX_SAFE_INTEGER || !is_segment(owner) || !is_segment(name) {
        return None;
    }
    Some((
        GitHubLocation {
            host: host.to_ascii_lowercase(),
            owner: owner.to_owned(),
            name: name.to_owned(),
        },
        number,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remote_shapes() {
        assert_eq!(
            parse_remote_url("git@github.com:Owner/Name.git"),
            Some(GitHubLocation {
                host: "github.com".into(),
                owner: "Owner".into(),
                name: "Name".into(),
            })
        );
        assert_eq!(
            parse_remote_url("https://user@GITHUB.COM:8443/owner/name/"),
            Some(GitHubLocation {
                host: "github.com:8443".into(),
                owner: "owner".into(),
                name: "name".into(),
            })
        );
        assert_eq!(
            parse_remote_url("ssh://git@github.com:22/owner/name.git"),
            Some(GitHubLocation {
                host: "github.com".into(),
                owner: "owner".into(),
                name: "name".into(),
            })
        );
        assert!(parse_remote_url("https://github.com/owner/name/extra").is_none());
        assert!(parse_remote_url("https://github.com/../name").is_none());
    }

    #[test]
    fn parses_pull_request_urls() {
        let (location, number) =
            parse_pull_request_url("https://GITHUB.COM/o/r/pull/12/files#x").unwrap();
        assert_eq!(number, 12);
        assert_eq!(location.host, "github.com");
        assert!(parse_pull_request_url("https://github.com/o/r/pull/0").is_none());
        assert!(parse_pull_request_url("https://github.com/o/r/pull/12x").is_none());
    }
}
