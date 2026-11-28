//! Address syntax for Git-backed market indexes, shared by the Host and Discover.

use std::error::Error;
use std::fmt::{self, Display, Formatter};

use url::{Host, Url};

const DEFAULT_PATH: &str = "index.json";

/// A Git remote and the file it provides to a market index.
#[derive(
    Clone, Debug, PartialEq, Eq, dsh_prelude::serde::Serialize, dsh_prelude::serde::Deserialize,
)]
#[serde(crate = "dsh_prelude::serde")]
pub struct GitMarketIndexSource {
    pub url: String,
    pub repository: String,
    pub path: String,
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
}

/// A Git index address cannot be used as a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitMarketIndexSourceError {
    message: String,
}

impl GitMarketIndexSourceError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The violated address rule.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Display for GitMarketIndexSourceError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for GitMarketIndexSourceError {}

type SourceResult<T> = Result<T, GitMarketIndexSourceError>;

fn starts_git_address(address: &str) -> bool {
    address.starts_with("git+https://") || address.starts_with("git+ssh://")
}

fn ssh_shorthand(address: &str) -> Option<&str> {
    const PREFIX: &str = "git@github.com:";
    if address.len() <= PREFIX.len() || !address[..PREFIX.len()].eq_ignore_ascii_case(PREFIX) {
        return None;
    }
    let repository = &address[PREFIX.len()..];
    if repository
        .chars()
        .any(|character| character.is_whitespace() || matches!(character, '?' | '#'))
    {
        return None;
    }
    Some(repository)
}

fn github_repository_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    let segments: Vec<&str> = rest.split('/').collect();
    let (owner, repository) = match segments.as_slice() {
        [owner, repository] => (*owner, *repository),
        [owner, repository, ""] => (*owner, *repository),
        _ => return false,
    };
    !owner.is_empty()
        && !repository.is_empty()
        && owner
            .bytes()
            .chain(repository.bytes())
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn host_with_port(url: &Url) -> String {
    let host = match url.host() {
        Some(Host::Ipv6(address)) => format!("[{address}]"),
        Some(_) => url.host_str().unwrap_or_default().to_owned(),
        None => String::new(),
    };
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    }
}

/// Recognize Git repository addresses without contacting the source.
pub fn is_git_market_index_source_address(input: &str) -> bool {
    let address = input.trim();
    if starts_git_address(address)
        || address.starts_with("ssh://")
        || ssh_shorthand(address).is_some()
    {
        return true;
    }
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if url.scheme() != "https" || url.host_str() == Some("raw.githubusercontent.com") {
        return false;
    }
    if host_with_port(&url) == "github.com" {
        github_repository_path(url.path())
    } else {
        let path = url.path();
        path.ends_with(".git") || path.ends_with(".git/")
    }
}

fn valid_ssh_user(username: &str) -> bool {
    let mut bytes = username.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn decoded_query_pairs(url: &Url) -> Vec<(String, String)> {
    url.query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

fn set_query_pairs(url: &mut Url, pairs: &[(String, String)]) {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    serializer.extend_pairs(
        pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    );
    let encoded = serializer.finish();
    url.set_query(if encoded.is_empty() {
        None
    } else {
        Some(&encoded)
    });
}

/// Implement `URLSearchParams.set`: replace the first occurrence, remove later
/// duplicates, and append an absent key.
fn set_query_param(url: &mut Url, key: &str, value: &str) {
    let existing = decoded_query_pairs(url);
    let mut result = Vec::with_capacity(existing.len() + 1);
    let mut replaced = false;
    for (existing_key, existing_value) in existing {
        if existing_key == key {
            if !replaced {
                result.push((key.to_owned(), value.to_owned()));
                replaced = true;
            }
        } else {
            result.push((existing_key, existing_value));
        }
    }
    if !replaced {
        result.push((key.to_owned(), value.to_owned()));
    }
    set_query_pairs(url, &result);
}

fn invalid_index_path(path: &str) -> bool {
    path.chars().any(|character| {
        (character <= '\u{1f}' && character != '\0') || character == '\u{7f}' || character == '\\'
    }) || path.chars().any(|character| character == '\0')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
}

fn invalid_ref(reference: &str) -> bool {
    reference.chars().any(|character| {
        character <= ' '
            || character == '\u{7f}'
            || matches!(character, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    }) || reference == "@"
        || reference == "HEAD"
        || reference.starts_with('-')
        || reference.contains("..")
        || reference.contains("@{")
        || reference.ends_with('.')
        || reference
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"))
}

fn append_query_param(url: &mut Url, key: &str, value: &str) {
    let mut pairs = decoded_query_pairs(url);
    pairs.push((key.to_owned(), value.to_owned()));
    set_query_pairs(url, &pairs);
}

/// Parse a Git index address for use as a source key and a Git remote.
pub fn parse_git_market_index_source(input: &str) -> SourceResult<GitMarketIndexSource> {
    if !starts_git_address(input) {
        return Err(GitMarketIndexSourceError::new(
            "Use a git+https or git+ssh index address",
        ));
    }
    let mut remote =
        Url::parse(&input[4..]).map_err(|_| GitMarketIndexSourceError::new("Invalid URL"))?;
    let ssh = remote.scheme() == "ssh";
    let password_nonempty = !remote.password().unwrap_or("").is_empty();
    if remote.as_str().contains('#')
        || password_nonempty
        || (if ssh {
            !valid_ssh_user(remote.username())
        } else {
            !remote.username().is_empty()
        })
    {
        return Err(GitMarketIndexSourceError::new(
            "Git index addresses cannot contain credentials or fragments; SSH addresses include an SSH user",
        ));
    }
    if remote.host_str().unwrap_or_default().is_empty()
        || remote.path().is_empty()
        || remote.path() == "/"
        || input
            .chars()
            .any(|character| character.is_whitespace() || character == '\\')
    {
        return Err(GitMarketIndexSourceError::new(
            "Use a Git repository address with a host and repository path",
        ));
    }
    if host_with_port(&remote) == "github.com" {
        if !github_repository_path(remote.path()) {
            return Err(GitMarketIndexSourceError::new(
                "Use the GitHub repository address and specify the index file separately",
            ));
        }
        let project = remote.path().trim_end_matches('/').to_owned();
        let canonical = if project.ends_with(".git") {
            project
        } else {
            format!("{project}.git")
        };
        remote.set_path(&canonical);
    }

    let options = decoded_query_pairs(&remote);
    let path = options
        .iter()
        .find(|(key, _)| key == "path")
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| DEFAULT_PATH.to_owned());
    let requested_ref = options
        .iter()
        .find(|(key, _)| key == "ref")
        .map(|(_, value)| value.clone());
    if options.iter().any(|(key, _)| key != "path" && key != "ref")
        || options.iter().filter(|(key, _)| key == "path").count() > 1
        || options.iter().filter(|(key, _)| key == "ref").count() > 1
    {
        return Err(GitMarketIndexSourceError::new(
            "A Git index address accepts one path and one ref option",
        ));
    }
    if invalid_index_path(&path) {
        return Err(GitMarketIndexSourceError::new(
            "Use an index file path relative to the repository root",
        ));
    }
    if let Some(reference) = &requested_ref {
        if invalid_ref(reference) {
            return Err(GitMarketIndexSourceError::new(
                "Use a Git branch name or a full commit SHA",
            ));
        }
    }
    let reference = requested_ref.map(|reference| {
        if reference.len() == 40 && reference.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            reference.to_ascii_lowercase()
        } else {
            reference
        }
    });

    remote.set_query(None);
    let repository = remote.as_str().to_owned();
    if path != DEFAULT_PATH {
        append_query_param(&mut remote, "path", &path);
    }
    if let Some(reference) = &reference {
        append_query_param(&mut remote, "ref", reference);
    }
    Ok(GitMarketIndexSource {
        url: format!("git+{}", remote.as_str()),
        repository,
        path,
        r#ref: reference,
    })
}

/// Turn a pasted Git repository link into an explicit Git index address.
pub fn git_market_index_source(
    input: &str,
    path: Option<&str>,
    reference: Option<&str>,
) -> SourceResult<String> {
    let address = input.trim();
    let remote_text = if let Some(repository) = ssh_shorthand(address) {
        format!("ssh://git@github.com/{repository}")
    } else {
        address.strip_prefix("git+").unwrap_or(address).to_owned()
    };
    let mut url =
        Url::parse(&remote_text).map_err(|_| GitMarketIndexSourceError::new("Invalid URL"))?;
    if let Some(path) = path.filter(|path| !path.is_empty()) {
        set_query_param(&mut url, "path", path);
    }
    if let Some(reference) = reference.filter(|reference| !reference.is_empty()) {
        set_query_param(&mut url, "ref", reference);
    }
    parse_git_market_index_source(&format!("git+{}", url.as_str())).map(|source| source.url)
}
