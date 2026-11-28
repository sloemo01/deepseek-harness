//! Index source URL validation shared by `setIndexes` and the per-use check of configured sources,
//! plus the Git index source address syntax.
//!
//! Ported from `packages/boot/plugin-market/src/index-url.ts` and
//! `packages/util/plugin-market-index/src/source.ts`.

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use url::Url;

/// A `plugin-market/*` Remote failure: code, message, and JSON-safe details.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteError {
    /// The `plugin-market/…` code.
    pub code: String,
    /// Human-readable message.
    pub message: String,
    /// Structured details carried on the wire.
    pub details: dsh_prelude::serde_json::Value,
}

impl RemoteError {
    /// Build one failure.
    pub fn new(
        code: &str,
        message: impl Into<String>,
        details: dsh_prelude::serde_json::Value,
    ) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            details,
        }
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RemoteError {}

static GIT_ADDRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^git\+(?:https|ssh)://").unwrap());
static SSH_SHORTHAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^git@github\.com:([^\s?#]+)$").unwrap());
static GITHUB_REPOSITORY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/[\w.-]+/[\w.-]+/?$").unwrap());
static SSH_USER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_.-]*$").unwrap());
const DEFAULT_PATH: &str = "index.json";

/// A Git remote and the file it provides to a market index.
#[derive(Debug, Clone, PartialEq)]
pub struct GitMarketIndexSource {
    /// The canonical index address.
    pub url: String,
    /// The remote without index options.
    pub repository: String,
    /// The repository-relative index file path.
    pub path: String,
    /// The branch or full commit SHA, when one is pinned.
    pub ref_: Option<String>,
}

/// An invalid Git index address.
#[derive(Debug, Clone, PartialEq)]
pub struct GitSourceError(pub String);

impl fmt::Display for GitSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GitSourceError {}

/// Recognize Git repository addresses without contacting the source.
pub fn is_git_market_index_source_address(input: &str) -> bool {
    let address = input.trim();
    if GIT_ADDRESS.is_match(address)
        || address.starts_with("ssh://")
        || SSH_SHORTHAND.is_match(address)
    {
        return true;
    }
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if url.scheme() != "https" || url.host_str() == Some("raw.githubusercontent.com") {
        return false;
    }
    static GIT_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.git/?$").unwrap());
    if url.host_str() == Some("github.com") {
        GITHUB_REPOSITORY.is_match(url.path())
    } else {
        GIT_SUFFIX.is_match(url.path())
    }
}

static BAD_PATH_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\x00-\x1f\x7f\\]").unwrap());
static BAD_REF_CHARS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\x00-\x20\x7f~^:?*\[\\]").unwrap());
static COMMIT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{40}$").unwrap());
static WHITESPACE_OR_BACKSLASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\\]").unwrap());

/// Parse a Git index address for use as a source key and a Git remote.
pub fn parse_git_market_index_source(input: &str) -> Result<GitMarketIndexSource, GitSourceError> {
    if !GIT_ADDRESS.is_match(input) {
        return Err(GitSourceError(
            "Use a git+https or git+ssh index address".into(),
        ));
    }
    let stripped = &input[4..];
    let mut remote = Url::parse(stripped)
        .map_err(|_| GitSourceError("Use a git+https or git+ssh index address".into()))?;
    let ssh = remote.scheme() == "ssh";
    let has_fragment = remote.fragment().is_some() || stripped.contains('#');
    let bad_user = if ssh {
        !SSH_USER.is_match(remote.username())
    } else {
        !remote.username().is_empty()
    };
    if has_fragment || remote.password().is_some() || bad_user {
        return Err(GitSourceError(
            "Git index addresses cannot contain credentials or fragments; SSH addresses include an SSH user".into(),
        ));
    }
    if remote.host_str().map_or(true, str::is_empty)
        || remote.path().is_empty()
        || remote.path() == "/"
        || WHITESPACE_OR_BACKSLASH.is_match(input)
    {
        return Err(GitSourceError(
            "Use a Git repository address with a host and repository path".into(),
        ));
    }
    if remote.host_str() == Some("github.com") && remote.port().is_none() {
        if !GITHUB_REPOSITORY.is_match(remote.path()) {
            return Err(GitSourceError(
                "Use the GitHub repository address and specify the index file separately".into(),
            ));
        }
        let project = remote.path().trim_end_matches('/').to_string();
        let canonical = if project.ends_with(".git") {
            project
        } else {
            format!("{project}.git")
        };
        remote.set_path(&canonical);
    }
    // Collect query options in first-seen order.
    let options: Vec<(String, String)> = remote
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let paths: Vec<&str> = options
        .iter()
        .filter(|(key, _)| key == "path")
        .map(|(_, value)| value.as_str())
        .collect();
    let refs: Vec<&str> = options
        .iter()
        .filter(|(key, _)| key == "ref")
        .map(|(_, value)| value.as_str())
        .collect();
    let unknown = options.iter().any(|(key, _)| key != "path" && key != "ref");
    if unknown || paths.len() > 1 || refs.len() > 1 {
        return Err(GitSourceError(
            "A Git index address accepts one path and one ref option".into(),
        ));
    }
    let path = paths.first().copied().unwrap_or(DEFAULT_PATH).to_string();
    let requested_ref = refs.first().copied().map(str::to_string);
    if BAD_PATH_CHARS.is_match(&path)
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(GitSourceError(
            "Use an index file path relative to the repository root".into(),
        ));
    }
    if let Some(reference) = &requested_ref {
        let bad_part = reference
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"));
        if BAD_REF_CHARS.is_match(reference)
            || reference == "@"
            || reference == "HEAD"
            || reference.starts_with('-')
            || reference.contains("..")
            || reference.contains("@{")
            || reference.ends_with('.')
            || bad_part
        {
            return Err(GitSourceError(
                "Use a Git branch name or a full commit SHA".into(),
            ));
        }
    }
    let reference = requested_ref.map(|reference| {
        if COMMIT_ID.is_match(&reference) {
            reference.to_lowercase()
        } else {
            reference
        }
    });
    remote.set_query(None);
    let repository = remote.to_string();
    let mut query = Vec::new();
    if path != DEFAULT_PATH {
        query.push(format!("path={}", urlencoding_simple(&path)));
    }
    if let Some(reference) = &reference {
        query.push(format!("ref={}", urlencoding_simple(reference)));
    }
    if !query.is_empty() {
        remote.set_query(Some(&query.join("&")));
    }
    Ok(GitMarketIndexSource {
        url: format!("git+{remote}"),
        repository,
        path,
        ref_: reference,
    })
}

/// Encode one query value the way `URLSearchParams` does for the characters that appear in paths and refs.
fn urlencoding_simple(value: &str) -> String {
    use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
    const QUERY: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'<')
        .add(b'>')
        .add(b'&')
        .add(b'=')
        .add(b'+')
        .add(b'%');
    utf8_percent_encode(value, QUERY).to_string()
}

/// Turn a pasted Git repository link into an explicit Git index address.
pub fn git_market_index_source(
    input: &str,
    path: Option<&str>,
    ref_: Option<&str>,
) -> Result<String, GitSourceError> {
    let address = input.trim();
    let rewritten = if let Some(captures) = SSH_SHORTHAND.captures(address) {
        format!("ssh://git@github.com/{}", &captures[1])
    } else {
        address.strip_prefix("git+").unwrap_or(address).to_string()
    };
    let mut url = Url::parse(&rewritten)
        .map_err(|_| GitSourceError("Use a git+https or git+ssh index address".into()))?;
    let mut query = Vec::new();
    if let Some(path) = path {
        if !path.is_empty() {
            query.push(format!("path={}", urlencoding_simple(path)));
        }
    }
    if let Some(reference) = ref_ {
        if !reference.is_empty() {
            query.push(format!("ref={}", urlencoding_simple(reference)));
        }
    }
    if !query.is_empty() {
        // Any existing query is replaced per `url.searchParams.set` in sequence; the source accepts
        // at most one path and one ref option.
        url.set_query(Some(&query.join("&")));
    }
    Ok(parse_git_market_index_source(&format!("git+{url}"))?.url)
}

/// Validate and normalize one index source URL.
///
/// # Errors
/// `plugin-market/invalid-index-url` for an invalid HTTP(S) or Git index address.
pub fn normalize_index_url(text: &str) -> Result<String, RemoteError> {
    if text.trim_start().starts_with("git+") {
        return match parse_git_market_index_source(text.trim()) {
            Ok(source) => Ok(source.url),
            Err(error) => Err(RemoteError::new(
                "plugin-market/invalid-index-url",
                error.0.clone(),
                dsh_prelude::serde_json::json!({ "url": "", "reason": "git-source" }),
            )),
        };
    }
    let url = match Url::parse(text.trim()) {
        Ok(url) => url,
        Err(_) => {
            return Err(RemoteError::new(
                "plugin-market/invalid-index-url",
                format!("Not an absolute URL: {text}"),
                dsh_prelude::serde_json::json!({ "url": text, "reason": "not-absolute" }),
            ));
        }
    };
    if url.scheme() != "https" && url.scheme() != "http" {
        return Err(RemoteError::new(
            "plugin-market/invalid-index-url",
            format!("Index URLs use http or https: {text}"),
            dsh_prelude::serde_json::json!({ "url": text, "reason": "scheme" }),
        ));
    }
    if url.username() != "" || url.password().is_some() || url.as_str().contains('#') {
        return Err(RemoteError::new(
            "plugin-market/invalid-index-url",
            format!("Index URLs carry no credentials or fragment: {text}"),
            dsh_prelude::serde_json::json!({ "url": text, "reason": "credentials-or-fragment" }),
        ));
    }
    Ok(url.to_string())
}
