//! Plugin market entry detail documents: document selection, Markdown decoding, image resolution,
//! language chains, repository URL recognition, and the caching detail reader.
//!
//! Ported from `packages/boot/plugin-market/src/detail.ts` and the read-only file/document helpers
//! of `packages/util/plugin-detail` (`files.ts`, `document.ts`).

use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use sha2::Digest;
use url::Url;

use crate::units::u099b::types::{PluginDetail, PluginDetailDocumentId, PluginDetailOrigin};

/// The failure kinds a detail reader reports.
pub type DetailFailureReason = &'static str;

/// `too-large` beyond a size limit.
pub const REASON_TOO_LARGE: DetailFailureReason = "too-large";
/// `network` when a source cannot be reached.
pub const REASON_NETWORK: DetailFailureReason = "network";
/// `denied` when Git refuses the repository with the user's credentials.
pub const REASON_DENIED: DetailFailureReason = "denied";
/// `git-unavailable` when the repository must be cloned and Git cannot run.
pub const REASON_GIT_UNAVAILABLE: DetailFailureReason = "git-unavailable";
/// `invalid` for a malformed locale file or `meta.detail`.
pub const REASON_INVALID: DetailFailureReason = "invalid";

/// A read that must not fall back: the source exists but refused, failed, or exceeded a limit.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailFailure {
    /// The failure kind a reader reports.
    pub reason: DetailFailureReason,
    /// The diagnostic, naming the source.
    pub message: String,
    /// Internal: a file over its read's size limit, which never deletes the clone it was read from.
    pub file_too_large: bool,
}

impl DetailFailure {
    /// Build one failure.
    pub fn new(reason: DetailFailureReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
            file_too_large: false,
        }
    }

    /// Build the file-too-large failure that keeps its clone usable.
    pub fn file_too_large(path: &str, max_bytes: u64) -> Self {
        Self {
            reason: REASON_TOO_LARGE,
            message: format!("{path} exceeds {max_bytes} bytes"),
            file_too_large: true,
        }
    }
}

impl fmt::Display for DetailFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DetailFailure {}

/// One file found by name lookup.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundFile {
    /// `/`-separated path relative to the source root.
    pub path: String,
    /// The file's bytes.
    pub bytes: Vec<u8>,
}

/// Files below one root, read by `/`-separated relative paths.
///
/// Mirrors the `DetailFiles` interface of `dsh-plugin-detail`; object-safe so file sources
/// (npm CDNs, repository clones, local directories) plug in behind one trait.
#[dsh_prelude::async_trait]
pub trait DetailFiles: Send + Sync {
    /// Identity of the files' content: two sources with the same key read the same bytes.
    fn key(&self) -> &str;
    /// Read one regular file: its bytes, or None when it does not exist.
    async fn read(&self, path: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, DetailFailure>;
    /// Read the README of a directory.
    async fn readme(&self, dir: &str, max_bytes: u64) -> Result<Option<FoundFile>, DetailFailure>;
}

/// README names tried in order where a source cannot list a directory.
pub const README_NAMES: [&str; 5] = [
    "README.md",
    "readme.md",
    "Readme.md",
    "README.markdown",
    "README",
];
static README_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^readme(?:\.md|\.markdown)?$").unwrap());

/// Join a directory and a file name into a root-relative path.
pub fn join_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Pick the README entry of a directory listing by the order of [`README_NAMES`], then by name.
pub fn readme_name(names: &[String]) -> Option<String> {
    let rank = |name: &str| -> usize {
        README_NAMES
            .iter()
            .position(|candidate| *candidate == name)
            .unwrap_or(README_NAMES.len())
    };
    let mut candidates: Vec<&String> = names
        .iter()
        .filter(|name| README_PATTERN.is_match(name))
        .collect();
    candidates.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    candidates.first().map(|name| (*name).clone())
}

/// Percent-encode each segment of a `/`-separated path for a URL.
pub fn encode_path(path: &str) -> String {
    use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
    // encodeURIComponent leaves ASCII alphanumerics and ! ' ( ) * - . _ ~ unescaped.
    const COMPONENT: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'#')
        .add(b'$')
        .add(b'%')
        .add(b'&')
        .add(b'+')
        .add(b',')
        .add(b'/')
        .add(b':')
        .add(b';')
        .add(b'<')
        .add(b'=')
        .add(b'>')
        .add(b'?')
        .add(b'@')
        .add(b'[')
        .add(b'\\')
        .add(b']')
        .add(b'^')
        .add(b'`')
        .add(b'{')
        .add(b'|')
        .add(b'}');
    path.split('/')
        .map(|segment| utf8_percent_encode(segment, COMPONENT).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// Every npm file CDN, in the default order.
pub const NPM_FILE_SOURCES: [&str; 3] = ["jsdelivr", "unpkg", "npmmirror"];

/// Order the configured npm file CDNs by a caller's preference.
pub fn npm_file_source_order(configured: &[String], preferred: &[String]) -> Vec<String> {
    let mut first: Vec<&String> = configured
        .iter()
        .filter(|source| preferred.contains(source))
        .collect();
    first.sort_by_key(|source| {
        preferred
            .iter()
            .position(|candidate| candidate == *source)
            .unwrap_or(preferred.len())
    });
    let mut ordered: Vec<String> = first.iter().map(|source| (*source).clone()).collect();
    for source in configured {
        if !ordered.contains(source) {
            ordered.push(source.clone());
        }
    }
    ordered
}

/// The npm file CDN URL forms.
pub fn npm_file_url(source: &str, name: &str, version: &str, path: &str) -> Option<String> {
    Some(match source {
        "jsdelivr" => format!(
            "https://cdn.jsdelivr.net/npm/{name}@{version}/{}",
            encode_path(path)
        ),
        "unpkg" => format!("https://unpkg.com/{name}@{version}/{}", encode_path(path)),
        "npmmirror" => format!(
            "https://registry.npmmirror.com/{name}/{version}/files/{}",
            encode_path(path)
        ),
        _ => return None,
    })
}

static LANGUAGE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z]{2,8}(?:-[a-z0-9]{1,8})*$").unwrap());

/// The languages a document is chosen in: the language, each shorter prefix, then English.
///
/// # Errors
/// When `language` is not a language id.
pub fn language_chain(language: &str) -> Result<Vec<String>, DetailFailure> {
    let id = language.to_lowercase();
    if !LANGUAGE_ID.is_match(&id) {
        return Err(DetailFailure::new(
            REASON_INVALID,
            format!("Not a language id: {language}"),
        ));
    }
    let parts: Vec<&str> = id.split('-').collect();
    let mut chain = Vec::new();
    for index in 0..parts.len() {
        chain.push(parts[..parts.len() - index].join("-"));
    }
    if !chain.contains(&"en".to_string()) {
        chain.push("en".to_string());
    }
    chain.dedup();
    Ok(chain)
}

/// A locale `meta.detail` value: a `/`-separated Markdown path relative to the package root.
pub fn detail_path(
    value: Option<&dsh_prelude::serde_json::Value>,
    label: &str,
) -> Result<Option<String>, DetailFailure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let invalid = |rule: &str| DetailFailure::new(REASON_INVALID, format!("{label} {rule}"));
    let text = match value {
        dsh_prelude::serde_json::Value::String(text) if text.trim() != "" => text.clone(),
        _ => return Err(invalid("must be a non-empty string")),
    };
    static SCHEME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z\d+.-]*:").unwrap());
    if text.contains('\\')
        || SCHEME.is_match(&text)
        || text
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(invalid("must be a relative path inside the package"));
    }
    static MARKDOWN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.(?:md|markdown)$").unwrap());
    if !MARKDOWN.is_match(&text) {
        return Err(invalid("must name a Markdown file"));
    }
    Ok(Some(text))
}

/// Decode a Markdown document: UTF-8 without a byte order mark, without leading YAML front matter.
pub fn markdown_of(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes).to_string();
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_string();
    static FRONT_MATTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)^---\r?\n.*?\r?\n---[ \t]*(?:\r?\n|$)").unwrap());
    FRONT_MATTER.replace(&text, "").to_string()
}

/// A package's detail document.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageDocument {
    /// `locale` for the file `meta.detail` names, `readme` for the package's README.
    pub origin: PackageDocumentOrigin,
    /// `/`-separated path of the document inside the files.
    pub path: String,
    /// The document, decoded by [`markdown_of`].
    pub markdown: String,
}

/// Where a package document comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageDocumentOrigin {
    /// The file `meta.detail` names.
    Locale,
    /// The package's README.
    Readme,
}

/// `meta.detail` of the first `locale/<language>.json` along the chain that declares one.
async fn locale_detail(
    files: &dyn DetailFiles,
    dir: &str,
    languages: &[String],
    max_bytes: u64,
) -> Result<Option<String>, DetailFailure> {
    static REGION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([a-z]{2,3})-([a-z]{2})$").unwrap());
    for language in languages {
        // Locale files are named by language id: lower case, and also with an upper-case two-letter region.
        let mut names = vec![language.clone()];
        if let Some(captures) = REGION.captures(language) {
            let upper = format!("{}-{}", &captures[1], captures[2].to_uppercase());
            if upper != *language {
                names.push(upper);
            }
        }
        for name in names {
            let path = join_path(dir, &format!("locale/{name}.json"));
            let Some(bytes) = files.read(&path, max_bytes).await? else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes).to_string();
            let parsed: Result<dsh_prelude::serde_json::Value, _> =
                dsh_prelude::serde_json::from_str(&text);
            let meta = match parsed {
                Ok(value) => value.get("meta").cloned(),
                Err(error) => {
                    return Err(DetailFailure::new(
                        REASON_INVALID,
                        format!("{path}: {error}"),
                    ));
                }
            };
            let detail_value = meta.as_ref().and_then(|meta| meta.get("detail").cloned());
            let detail = detail_path(detail_value.as_ref(), &format!("{path}: meta.detail"))?;
            if detail.is_some() {
                return Ok(detail);
            }
            break;
        }
    }
    Ok(None)
}

/// Read a package's detail document: the Markdown file `meta.detail` names for the first language
/// of the chain that declares one, otherwise its README.
pub async fn read_package_document(
    files: &dyn DetailFiles,
    dir: &str,
    languages: &[String],
    max_bytes: u64,
) -> Result<Option<PackageDocument>, DetailFailure> {
    if let Some(detail) = locale_detail(files, dir, languages, max_bytes).await? {
        let path = join_path(dir, &detail);
        let Some(bytes) = files.read(&path, max_bytes).await? else {
            return Err(DetailFailure::new(
                REASON_INVALID,
                format!("{path}, named by meta.detail, does not exist"),
            ));
        };
        return Ok(Some(PackageDocument {
            origin: PackageDocumentOrigin::Locale,
            path,
            markdown: markdown_of(&bytes),
        }));
    }
    let readme = files.readme(dir, max_bytes).await?;
    Ok(readme.map(|readme| PackageDocument {
        origin: PackageDocumentOrigin::Readme,
        path: readme.path,
        markdown: markdown_of(&readme.bytes),
    }))
}

/// Image file types served beside a document, by lower-case extension.
fn image_media_type(extension: &str) -> Option<&'static str> {
    Some(match extension {
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".avif" => "image/avif",
        ".svg" => "image/svg+xml",
        _ => return None,
    })
}

/// POSIX-style normalize of a `/`-separated relative path, resolving `.` and `..` textually.
fn posix_normalize(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {
                if out.is_empty() && segment.is_empty() && absolute {
                    // leading slash handled by `absolute`
                }
                continue;
            }
            ".." => {
                if out.last().is_some_and(|last| *last != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            segment => out.push(segment),
        }
    }
    let joined = out.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// POSIX dirname of a `/`-separated path.
fn posix_dirname(path: &str) -> String {
    match path.rfind('/') {
        None => ".".to_string(),
        Some(0) => "/".to_string(),
        Some(position) => path[..position].to_string(),
    }
}

/// POSIX join of two `/`-separated paths.
fn posix_join(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Resolve an image destination a document writes.
///
/// Returns the image's path inside the files and its media type, or None for a malformed
/// destination, a path that leaves the root, or an unsupported type.
pub fn detail_image(document: &str, authored: &str) -> Option<(String, String)> {
    static QUERY_FRAGMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)[?#].*$").unwrap());
    let stripped = QUERY_FRAGMENT.replace(authored, "").to_string();
    let decoded = percent_encoding::percent_decode_str(&stripped)
        .decode_utf8()
        .ok()?;
    if decoded.contains('\\') || decoded.contains('\0') {
        return None;
    }
    let joined = if let Some(rest) = decoded.strip_prefix('/') {
        rest.to_string()
    } else {
        posix_join(&posix_dirname(document), &decoded)
    };
    let path = posix_normalize(&joined);
    if path == "." || path.starts_with("../") || path == ".." || path.starts_with('/') {
        return None;
    }
    let extension = match path.rfind('.') {
        Some(position) if position > path.rfind('/').unwrap_or(0) => {
            path[position..].to_lowercase()
        }
        _ => return None,
    };
    let media = image_media_type(&extension)?;
    Some((path, media.to_string()))
}

/// A repository as single-file APIs and Git address it.
#[derive(Debug, Clone, PartialEq)]
pub struct RepositoryRef {
    /// Lower-case host name, without port.
    pub host: String,
    /// The project path below the host, such as `owner/repo`.
    pub project: String,
    /// URL Git fetches from.
    pub url: String,
}

/// A repository directory whose README is the last detail source.
#[derive(Debug, Clone, PartialEq)]
pub struct RepositoryLocation {
    /// The repository.
    pub repository: RepositoryRef,
    /// Package directory inside the repository, `''` for its root.
    pub directory: String,
}

/// Recognize a hosted Git shorthand or URL the way `hosted-git-info` does for the forges the market
/// reads: GitHub (`github.com`) owner/project forms, other http(s) URLs by path.
fn hosted_git_info(url: &str) -> Option<(String, String)> {
    // Shorthands: `github:o/r`, `o/r` are not parsed here — manifests carry URLs in practice.
    // GitHub web page URLs: https://github.com/owner/repo[/tree/...][.git]
    let parsed = Url::parse(url.strip_prefix("git+").unwrap_or(url)).ok()?;
    if parsed.scheme() != "https"
        && parsed.scheme() != "http"
        && parsed.scheme() != "ssh"
        && parsed.scheme() != "git"
    {
        return None;
    }
    let host = parsed.host_str()?.to_lowercase();
    let segments: Vec<&str> = parsed
        .path()
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if host == "github.com"
        || host.ends_with(".github.com")
        || host == "gitlab.com"
        || host == "bitbucket.org"
    {
        if segments.len() < 2 {
            return None;
        }
        let project = format!("{}/{}", segments[0], segments[1].trim_end_matches(".git"));
        return Some((host, project));
    }
    None
}

/// The repository a URL or shorthand names.
///
/// Hosts npm knows by their owner and project, so a GitHub page such as `/o/r/tree/main/pkg` names
/// `o/r`; other http(s) URLs by their path, without a GitLab `/-/` page suffix.
pub fn repository_of(url: &str) -> Option<RepositoryRef> {
    // A committish such as `#semver:^1` names a revision, not the repository.
    static HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#.*$").unwrap());
    let declared = HASH.replace(url, "").to_string();
    if let Some((domain, project)) = hosted_git_info(&declared) {
        if domain == "gist.github.com" {
            return None;
        }
        return Some(RepositoryRef {
            host: domain.to_lowercase(),
            url: format!("https://{domain}/{project}.git"),
            project,
        });
    }
    let address = declared
        .strip_prefix("git+")
        .unwrap_or(&declared)
        .to_string();
    let parsed = Url::parse(&address).ok()?;
    static GITLAB_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/-/.*$").unwrap());
    static TRIM_SLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/+|/+$").unwrap());
    static DOT_GIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.git$").unwrap());
    let without_pages = GITLAB_SUFFIX.replace(parsed.path(), "").to_string();
    let trimmed = TRIM_SLASHES.replace(&without_pages, "").to_string();
    let project = DOT_GIT.replace(&trimmed, "").to_string();
    if (parsed.scheme() != "https" && parsed.scheme() != "http")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || project.split('/').count() < 2
    {
        return None;
    }
    let host = parsed.host_str()?.to_lowercase();
    let port = parsed
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    Some(RepositoryRef {
        host,
        project: project.clone(),
        url: format!(
            "{}://{}{}/{}.git",
            parsed.scheme(),
            parsed.host_str()?,
            port,
            project
        ),
    })
}

/// A `/`-separated directory without empty, `.`, or `..` segments; None for one that leaves its root.
fn normalized_directory(directory: &str) -> Option<String> {
    static BACKSLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\+").unwrap());
    let forward = directory.replace('\\', "/");
    let _ = BACKSLASHES;
    let normalized = posix_normalize(&forward).trim_end_matches('/').to_string();
    if normalized == "." || normalized.is_empty() {
        return Some(String::new());
    }
    if normalized == ".." || normalized.starts_with("../") || normalized.starts_with('/') {
        return None;
    }
    Some(normalized)
}

/// Parse a manifest `repository` into the repository and directory its README is read from.
pub fn manifest_repository(value: &dsh_prelude::serde_json::Value) -> Option<RepositoryLocation> {
    let object = value.as_object();
    let declared = match object {
        Some(object) => object.get("url")?,
        None => value,
    };
    let declared = declared.as_str()?;
    let repository = repository_of(declared)?;
    let directory = object
        .and_then(|object| object.get("directory"))
        .and_then(|directory| directory.as_str())
        .map(|directory| normalized_directory(directory).unwrap_or_default())
        .unwrap_or_default();
    Some(RepositoryLocation {
        repository,
        directory,
    })
}

/// Where one package's detail sources are.
pub enum DetailRepository {
    /// A repository read at its default branch.
    At(RepositoryLocation),
    /// Read `repository` from the package's `package.json`.
    Manifest,
    /// No repository source.
    None,
}

/// Where one package's detail sources are.
pub struct DetailLocation {
    /// The package's files, when they can be read.
    pub files: Option<std::sync::Arc<dyn DetailFiles>>,
    /// Package directory inside `files`, `''` for its root.
    pub dir: String,
    /// The repository read last, at its default branch.
    pub repository: DetailRepository,
}

/// Limits of detail documents and their images.
#[derive(Debug, Clone, Copy)]
pub struct DetailLimits {
    /// Largest detail document in bytes.
    pub max_document_bytes: u64,
    /// Largest image beside a detail document in bytes.
    pub max_image_bytes: u64,
    /// Lifetime of a read result, including a failure that a retry would repeat, in milliseconds.
    pub ttl_ms: u64,
}

/// Failures that reading again within `ttlMs` would repeat.
const LASTING_FAILURES: [DetailFailureReason; 3] =
    [REASON_TOO_LARGE, REASON_DENIED, REASON_INVALID];

/// A read document and the files its images resolve against.
struct DetailDocument {
    files: std::sync::Arc<dyn DetailFiles>,
    /// Path of the document inside `files`.
    path: String,
    /// When a read returned the document or an image beside it was served last.
    used_at: u64,
}

/// A cached read: the document, or a failure that reading again would repeat.
enum CachedRead {
    Value(PluginDetail, u64),
    Failure(DetailFailure, u64),
}

/// Milliseconds since the Unix epoch.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Reads and caches detail documents for one service.
///
/// The repository fallback files must be supplied per location: the read itself mirrors
/// `DetailReader` of `packages/boot/plugin-market/src/detail.ts`, including result caching,
/// shared concurrent reads at the caller level, and document id lifecycle.
pub struct DetailReader {
    limits: DetailLimits,
    results: HashMap<String, CachedRead>,
    documents: HashMap<PluginDetailDocumentId, DetailDocument>,
}

impl DetailReader {
    /// One reader with its limits.
    pub fn new(limits: DetailLimits) -> Self {
        Self {
            limits,
            results: HashMap::new(),
            documents: HashMap::new(),
        }
    }

    /// The cache key of one read.
    fn key_of(location: &DetailLocation, languages: &[String]) -> String {
        let files_key = location
            .files
            .as_ref()
            .map(|files| files.key().to_string())
            .unwrap_or_default();
        let repository_key = match &location.repository {
            DetailRepository::Manifest => "manifest".to_string(),
            DetailRepository::None => String::new(),
            DetailRepository::At(location) => {
                format!("{}:{}", location.repository.url, location.directory)
            }
        };
        dsh_prelude::serde_json::to_string(&dsh_prelude::serde_json::json!([
            files_key,
            location.dir,
            repository_key,
            languages
        ]))
        .unwrap_or_default()
    }

    /// Drop expired cache entries and forgotten documents.
    pub fn expire(&mut self) {
        let now = now_ms();
        self.results.retain(|_, cached| match cached {
            CachedRead::Value(_, expires) | CachedRead::Failure(_, expires) => *expires > now,
        });
        self.documents
            .retain(|_, document| now.saturating_sub(document.used_at) <= self.limits.ttl_ms);
    }

    /// Serve a cached read when one is fresh.
    pub fn cached(
        &mut self,
        location: &DetailLocation,
        languages: &[String],
    ) -> Option<Result<PluginDetail, DetailFailure>> {
        let key = Self::key_of(location, languages);
        enum Hit {
            Value(PluginDetail),
            Failure(DetailFailure),
        }
        let now = now_ms();
        let hit = match self.results.get(&key) {
            Some(CachedRead::Value(value, expires)) if *expires > now => {
                Some(Hit::Value(value.clone()))
            }
            Some(CachedRead::Failure(failure, expires)) if *expires > now => {
                Some(Hit::Failure(failure.clone()))
            }
            _ => None,
        };
        match hit {
            Some(Hit::Value(value)) => {
                if let PluginDetail::Found { document, .. } = &value {
                    self.use_document(document);
                }
                Some(Ok(value))
            }
            Some(Hit::Failure(failure)) => Some(Err(failure)),
            None => None,
        }
    }

    /// Cache a completed read result.
    pub fn remember(
        &mut self,
        location: &DetailLocation,
        languages: &[String],
        result: &Result<PluginDetail, DetailFailure>,
    ) {
        self.expire();
        let key = Self::key_of(location, languages);
        let expires = now_ms() + self.limits.ttl_ms;
        match result {
            Ok(value) => {
                self.results
                    .insert(key, CachedRead::Value(value.clone(), expires));
            }
            Err(failure) if LASTING_FAILURES.contains(&failure.reason) => {
                self.results
                    .insert(key, CachedRead::Failure(failure.clone(), expires));
            }
            Err(_) => {}
        }
    }

    /// Read a package's detail document, reusing a fresh cached result unless `refresh` is set,
    /// caching the outcome as `DetailReader.read` does.
    pub async fn read(
        &mut self,
        location: &DetailLocation,
        languages: &[String],
        refresh: bool,
        repository_files: &dyn Fn(&RepositoryRef) -> Option<std::sync::Arc<dyn DetailFiles>>,
    ) -> Result<PluginDetail, DetailFailure> {
        if !refresh {
            if let Some(cached) = self.cached(location, languages) {
                return cached;
            }
        }
        let result = resolve_detail(self, location, languages, repository_files).await;
        self.remember(location, languages, &result);
        result
    }

    /// Register a found document and answer its detail.
    pub fn found(
        &mut self,
        origin: PluginDetailOrigin,
        files: std::sync::Arc<dyn DetailFiles>,
        path: &str,
        markdown: String,
    ) -> PluginDetail {
        let digest = sha2::Sha256::digest(format!("{}\0{path}", files.key()).as_bytes());
        let document = hex::encode(digest)[..32].to_string();
        self.documents.insert(
            document.clone(),
            DetailDocument {
                files,
                path: path.to_string(),
                used_at: now_ms(),
            },
        );
        self.use_document(&document);
        PluginDetail::Found {
            origin,
            markdown,
            document,
        }
    }

    /// Mark a document used and forget documents unused for `ttlMs`.
    fn use_document(&mut self, id: &str) -> bool {
        let now = now_ms();
        let ttl = self.limits.ttl_ms;
        self.documents
            .retain(|_, document| now.saturating_sub(document.used_at) <= ttl);
        if let Some(document) = self.documents.get_mut(id) {
            document.used_at = now;
            true
        } else {
            false
        }
    }

    /// Read an image beside a document: resolution only; the bytes are read by the caller through
    /// the returned files.
    ///
    /// Returns the files key, path inside the files, and media type, or None for an unknown
    /// document, a path outside its root, or an unsupported image type.
    pub fn image_location(&mut self, id: &str, authored: &str) -> Option<(String, String, String)> {
        if !self.use_document(id) {
            return None;
        }
        let document = self.documents.get(id)?;
        let (path, media_type) = detail_image(&document.path, authored)?;
        Some((document.files.key().to_string(), path, media_type))
    }

    /// The files of a document for image reads.
    pub fn document_files(
        &mut self,
        id: &str,
    ) -> Option<(std::sync::Arc<dyn DetailFiles>, String)> {
        if !self.use_document(id) {
            return None;
        }
        let document = self.documents.get(id)?;
        Some((document.files.clone(), document.path.clone()))
    }
}

/// Resolve the detail document of one location, mirroring `DetailReader.resolve`:
/// the package document its files select, otherwise the README of the repository directory the
/// entry or its manifest declares.
pub async fn resolve_detail(
    reader: &mut DetailReader,
    location: &DetailLocation,
    languages: &[String],
    repository_files: &dyn Fn(&RepositoryRef) -> Option<std::sync::Arc<dyn DetailFiles>>,
) -> Result<PluginDetail, DetailFailure> {
    let mut repository = match &location.repository {
        DetailRepository::At(location) => Some(location.clone()),
        _ => None,
    };
    if let Some(files) = &location.files {
        let document = read_package_document(
            files.as_ref(),
            &location.dir,
            languages,
            reader.limits.max_document_bytes,
        )
        .await?;
        if let Some(document) = document {
            let origin = match document.origin {
                PackageDocumentOrigin::Locale => PluginDetailOrigin::Locale,
                PackageDocumentOrigin::Readme => PluginDetailOrigin::Readme,
            };
            return Ok(reader.found(origin, files.clone(), &document.path, document.markdown));
        }
        if matches!(location.repository, DetailRepository::Manifest) {
            let path = join_path(&location.dir, "package.json");
            if let Some(bytes) = files.read(&path, reader.limits.max_document_bytes).await? {
                let text = String::from_utf8_lossy(&bytes).to_string();
                if let Ok(value) =
                    dsh_prelude::serde_json::from_str::<dsh_prelude::serde_json::Value>(&text)
                {
                    if let Some(repository_value) = value.get("repository") {
                        repository = manifest_repository(repository_value);
                    }
                }
            }
        }
    }
    let Some(repository) = repository else {
        return Ok(PluginDetail::None);
    };
    let Some(files) = repository_files(&repository.repository) else {
        return Ok(PluginDetail::None);
    };
    let readme = files
        .readme(&repository.directory, reader.limits.max_document_bytes)
        .await?;
    match readme {
        None => Ok(PluginDetail::None),
        Some(readme) => Ok(reader.found(
            PluginDetailOrigin::Repository,
            files,
            &readme.path,
            markdown_of(&readme.bytes),
        )),
    }
}
