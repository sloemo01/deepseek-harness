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

fn split_user_host_path(rest: &str, keep_port: bool) -> Option<(&str, &str)> {
    if rest.starts_with('/') {
        return None;
    }
    let no_user = if let Some((user, after)) = rest.split_once('@') {
        if user.is_empty() || user.contains('/') {
            return None;
        }
        after
    } else {
        rest
    };
    let (authority, path) = no_user.split_once('/')?;
    if authority.is_empty() || path.is_empty() {
        return None;
    }
    let host = if keep_port {
        let (name, port) = authority.rsplit_once(':').unwrap_or((authority, ""));
        if authority.contains(':') {
            if name.is_empty()
                || name.contains('/')
                || port.is_empty()
                || !port.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
        }
        authority
    } else {
        let (name, port) = authority.split_once(':').unwrap_or((authority, ""));
        if authority.contains(':')
            && (port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return None;
        }
        name
    };
    if host.is_empty() || host.contains('/') {
        return None;
    }
    Some((host, path))
}

/// Parse a Git remote URL. HTTP(S) ports belong to the host identity; SSH and
/// Git transport ports do not.
pub fn parse_remote_url(url: &str) -> Option<GitHubLocation> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let scheme_len = if lower.starts_with("https://") { 8 } else { 7 };
        let (host, path) = split_user_host_path(&trimmed[scheme_len..], true)?;
        return location(host, path);
    }
    if lower.starts_with("ssh://") || lower.starts_with("git://") {
        let scheme_len = 6;
        let (host, path) = split_user_host_path(&trimmed[scheme_len..], false)?;
        return location(host, path);
    }
    // Scp-like `[user@]host:owner/name`, excluding every `scheme://` shape.
    if trimmed.contains("://") {
        return None;
    }
    let no_user = if let Some((user, after)) = trimmed.split_once('@') {
        if user.is_empty() || user.contains('/') || user.contains(':') {
            return None;
        }
        after
    } else {
        trimmed
    };
    let (host, path) = no_user.split_once(':')?;
    if host.is_empty() || host.contains('/') || path.is_empty() || path.starts_with("//") {
        return None;
    }
    location(host, path)
}

/// Parse a pull request web URL such as
/// `https://github.com/owner/name/pull/12/files`.
pub fn parse_pull_request_url(url: &str) -> Option<(GitHubLocation, u64)> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let scheme_len = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return None;
    };
    let rest = &trimmed[scheme_len..];
    let mut parts = rest.split('/');
    let host = parts.next()?;
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next()? != "pull" {
        return None;
    }
    let digits_and_tail = parts.next()?;
    let digit_len = digits_and_tail
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digit_len == 0 {
        return None;
    }
    let tail = &digits_and_tail[digit_len..];
    if !tail.is_empty() && !matches!(tail.as_bytes()[0], b'/' | b'?' | b'#') {
        return None;
    }
    // There may be path segments after the delimiter, but no other shape.
    let number = digits_and_tail[..digit_len].parse::<u64>().ok()?;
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
