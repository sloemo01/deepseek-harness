//! Address syntax for Git-backed market indexes, shared by the Host and
//! Discover (`packages/util/plugin-market-index/src/source.ts`).
//!
//! The port keeps the oracle's validation order and error behavior: every
//! refusal is a plain error whose boolean-success shape the dialog maps to
//! `sourceInvalidGit`. Parsing uses the `url` crate, which implements the same
//! WHATWG URL semantics as the oracle's `URL`.

use dsh_ui_prelude::gpui::http_client::Url;

const DEFAULT_PATH: &str = "index.json";

/// A Git remote and the file it provides to a market index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitMarketIndexSource {
    /// The canonical index address, `git+` prefix and options included.
    pub url: String,
    /// The remote without index options.
    pub repository: String,
    /// Repository-relative index file.
    pub path: String,
    /// Branch or full commit SHA; absent means the default branch.
    pub git_ref: Option<String>,
}

/// Whether a trimmed address starts with the explicit Git index prefix.
fn has_git_prefix(address: &str) -> bool {
    address.starts_with("git+https://") || address.starts_with("git+ssh://")
}

/// The `git@github.com:owner/repo` shorthand's repository part.
fn ssh_shorthand(address: &str) -> Option<&str> {
    let lower = address.to_ascii_lowercase();
    if !lower.starts_with("git@github.com:") || lower.starts_with("git+") {
        return None;
    }
    let rest = &address["git@github.com:".len()..];
    if rest.is_empty()
        || rest.bytes().any(|b| b == b'?' || b == b'#')
        || rest.chars().any(char::is_whitespace)
    {
        return None;
    }
    Some(rest)
}

/// `\w` as the ECMAScript regex defines it: ASCII alphanumeric and underscore.
fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `^\/[\w.-]+\/[\w.-]+\/?$` over a URL pathname.
fn github_repository_path(pathname: &str) -> bool {
    let stripped = pathname.strip_prefix('/').unwrap_or(pathname);
    let stripped = stripped.strip_suffix('/').unwrap_or(stripped);
    let mut parts = stripped.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let segment = |part: &str| {
        !part.is_empty() && part.bytes().all(|b| word_byte(b) || b == b'.' || b == b'-')
    };
    segment(owner) && segment(repo)
}

/// `^[A-Za-z0-9_][A-Za-z0-9_.-]*$` for SSH users.
fn ssh_user(user: &str) -> bool {
    let mut bytes = user.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-')
}

/**
 * Recognize Git repository addresses without contacting the source.
 *
 * @returns whether the address identifies a Git repository; other addresses
 * use direct JSON validation.
 */
pub fn is_git_market_index_source_address(input: &str) -> bool {
    let address = input.trim();
    if has_git_prefix(address) || address.starts_with("ssh://") || ssh_shorthand(address).is_some()
    {
        return true;
    }
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if url.scheme() != "https" || url.host_str() == Some("raw.githubusercontent.com") {
        return false;
    }
    if url.host_str() == Some("github.com") {
        github_repository_path(url.path())
    } else {
        // `\.git\/?$` on the pathname.
        let path = url.path().strip_suffix('/').unwrap_or(url.path());
        path.ends_with(".git")
    }
}

fn parse_error(message: &str) -> String {
    message.to_owned()
}

/**
 * Parse a Git index address for use as a source key and a Git remote. The
 * options belong to the index address.
 *
 * Returns `Err` for an unsupported remote, option, repository-relative path,
 * or ref.
 */
pub fn parse_git_market_index_source(input: &str) -> Result<GitMarketIndexSource, String> {
    if !has_git_prefix(input) {
        return Err(parse_error("Use a git+https or git+ssh index address"));
    }
    let mut remote = Url::parse(&input[4..])
        .map_err(|_| parse_error("Use a git+https or git+ssh index address"))?;
    let ssh = remote.scheme() == "ssh";
    if remote.fragment().is_some()
        || remote.password().is_some()
        || (if ssh {
            !ssh_user(remote.username())
        } else {
            !remote.username().is_empty()
        })
    {
        return Err(parse_error(
            "Git index addresses cannot contain credentials or fragments; SSH addresses include an SSH user",
        ));
    }
    if remote.host_str().is_none_or(str::is_empty)
        || remote.path().is_empty()
        || remote.path() == "/"
        || input.chars().any(|c| c.is_whitespace() || c == '\\')
    {
        return Err(parse_error(
            "Use a Git repository address with a host and repository path",
        ));
    }
    if remote.host_str() == Some("github.com") {
        if !github_repository_path(remote.path()) {
            return Err(parse_error(
                "Use the GitHub repository address and specify the index file separately",
            ));
        }
        let project = remote.path().trim_end_matches('/').to_owned();
        let project = if project.ends_with(".git") {
            project
        } else {
            format!("{project}.git")
        };
        remote.set_path(&project);
    }
    // Read the options before clearing the query, in insertion order.
    let pairs: Vec<(String, String)> = remote
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let unknown = pairs.iter().any(|(key, _)| key != "path" && key != "ref");
    let paths: Vec<&str> = pairs
        .iter()
        .filter(|(key, _)| key == "path")
        .map(|(_, value)| value.as_str())
        .collect();
    let refs: Vec<&str> = pairs
        .iter()
        .filter(|(key, _)| key == "ref")
        .map(|(_, value)| value.as_str())
        .collect();
    let path = paths.first().copied().unwrap_or(DEFAULT_PATH).to_owned();
    let requested_ref = refs.first().copied();
    if unknown || paths.len() > 1 || refs.len() > 1 {
        return Err(parse_error(
            "A Git index address accepts one path and one ref option",
        ));
    }
    let bad_path_char = path
        .chars()
        .any(|c| (c as u32) <= 0x1f || c as u32 == 0x7f || c == '\\');
    if bad_path_char
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(parse_error(
            "Use an index file path relative to the repository root",
        ));
    }
    if let Some(reference) = requested_ref {
        let bad_ref_char = reference.chars().any(|c| {
            (c as u32) <= 0x20
                || c as u32 == 0x7f
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        });
        if bad_ref_char
            || reference == "@"
            || reference == "HEAD"
            || reference.starts_with('-')
            || reference.contains("..")
            || reference.contains("@{")
            || reference.ends_with('.')
            || reference
                .split('/')
                .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"))
        {
            return Err(parse_error("Use a Git branch name or a full commit SHA"));
        }
    }
    let sha40 = |value: &str| value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit());
    let git_ref = requested_ref.map(|reference| {
        if sha40(reference) {
            reference.to_ascii_lowercase()
        } else {
            reference.to_owned()
        }
    });
    remote.set_query(None);
    let repository = remote.as_str().to_owned();
    let mut canonical = remote;
    // Opening the query serializer writes `?` even when nothing is appended;
    // WHATWG URL drops the empty query, so only append when options exist.
    if path != DEFAULT_PATH || git_ref.is_some() {
        let mut query = canonical.query_pairs_mut();
        if path != DEFAULT_PATH {
            query.append_pair("path", &path);
        }
        if let Some(reference) = &git_ref {
            query.append_pair("ref", reference);
        }
    }
    Ok(GitMarketIndexSource {
        url: format!("git+{}", canonical.as_str()),
        repository,
        path,
        git_ref,
    })
}

/**
 * Turn a pasted Git repository link into an explicit Git index address.
 *
 * `path` and `git_ref` override the repository-relative index file and the
 * branch or full commit SHA when non-empty. Returns `Err` when the address or
 * options cannot be used by a Git index source.
 */
pub fn git_market_index_source(
    input: &str,
    path: Option<&str>,
    git_ref: Option<&str>,
) -> Result<String, String> {
    let address = input.trim();
    let base = match ssh_shorthand(address) {
        Some(repository) => format!("ssh://git@github.com/{repository}"),
        None => address.strip_prefix("git+").unwrap_or(address).to_owned(),
    };
    let mut url =
        Url::parse(&base).map_err(|_| parse_error("Use a git+https or git+ssh index address"))?;
    // `searchParams.set` replaces existing pairs of its key.
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let set = |pairs: &mut Vec<(String, String)>, key: &str, value: &str| {
        pairs.retain(|(existing, _)| existing != key);
        pairs.push((key.to_owned(), value.to_owned()));
    };
    if let Some(path) = path.filter(|path| !path.is_empty()) {
        set(&mut pairs, "path", path);
    }
    if let Some(reference) = git_ref.filter(|reference| !reference.is_empty()) {
        set(&mut pairs, "ref", reference);
    }
    url.set_query(None);
    if !pairs.is_empty() {
        let mut query = url.query_pairs_mut();
        for (key, value) in &pairs {
            query.append_pair(key, value);
        }
    }
    Ok(parse_git_market_index_source(&format!("git+{}", url.as_str()))?.url)
}
