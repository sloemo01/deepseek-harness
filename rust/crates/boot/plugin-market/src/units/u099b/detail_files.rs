//! Remote file sources for detail documents: bounded HTTP reads, npm package files on public CDNs,
//! and Git repository files through GitHub or GitLab single-file APIs with a cached partial clone
//! as fallback.
//!
//! Ported from `packages/util/plugin-detail/src/files.ts` (`fetchBody`, npm file sources) and
//! `packages/boot/plugin-market/src/detail-files.ts`.

use std::sync::Arc;
use std::time::Duration;

use crate::units::u099b::detail::{
    DetailFailure, DetailFiles, FoundFile, encode_path, npm_file_url,
};
use crate::units::u099b::repository_cache::RepositoryCache;

/// Redirects followed within one origin; a redirect to another origin is not followed.
const MAX_REDIRECTS: u32 = 3;

/// One HTTP answer: the body of a 2xx response, or the status of any other.
pub enum FetchedBody {
    /// Body of a 2xx answer.
    Ok(Vec<u8>),
    /// Status of any other answer.
    Failed(u16),
}

/// GET a URL, following redirects within its origin, and read the body up to `max_bytes`.
///
/// # Errors
/// `network` when no response arrives or the body fails, `too-large` over `max_bytes`.
pub async fn fetch_body(
    url: &str,
    max_bytes: u64,
    timeout_ms: u64,
) -> Result<FetchedBody, DetailFailure> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .map_err(|error| {
            DetailFailure::new("network", format!("Could not fetch {url}: {error}"))
        })?;
    let origin = reqwest::Url::parse(url)
        .ok()
        .map(|parsed| parsed.origin().ascii_serialization());
    let mut target = url.to_string();
    let mut response = None;
    for _hop in 0..=MAX_REDIRECTS {
        let answer = client.get(&target).send().await.map_err(|error| {
            DetailFailure::new("network", format!("Could not fetch {target}: {error}"))
        })?;
        let status = answer.status().as_u16();
        let location = if (300..400).contains(&status) {
            answer
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        } else {
            None
        };
        let same_origin = location.as_ref().is_some_and(|location| {
            reqwest::Url::parse(&target)
                .and_then(|base| base.join(location))
                .ok()
                .map(|resolved| Some(resolved.origin().ascii_serialization()) == origin)
                .unwrap_or(false)
        });
        if location.is_none() || !same_origin {
            response = Some(answer);
            break;
        }
        let base = reqwest::Url::parse(&target).map_err(|_| {
            DetailFailure::new("network", format!("Could not fetch {target}: invalid URL"))
        })?;
        target = base
            .join(location.as_deref().unwrap_or(""))
            .map(|resolved| resolved.to_string())
            .map_err(|_| {
                DetailFailure::new(
                    "network",
                    format!("Could not fetch {target}: invalid redirect"),
                )
            })?;
        response = Some(answer);
    }
    let answer = match response {
        Some(answer) => answer,
        None => {
            return Err(DetailFailure::new(
                "network",
                format!("Could not fetch {url}: no response"),
            ));
        }
    };
    if !answer.status().is_success() {
        return Ok(FetchedBody::Failed(answer.status().as_u16()));
    }
    if answer
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > max_bytes)
    {
        return Err(DetailFailure::file_too_large(url, max_bytes));
    }
    let bytes = answer
        .bytes()
        .await
        .map_err(|error| DetailFailure::new("network", format!("Could not read {url}: {error}")))?;
    if bytes.len() as u64 > max_bytes {
        return Err(DetailFailure::file_too_large(url, max_bytes));
    }
    Ok(FetchedBody::Ok(bytes.to_vec()))
}

/// Files of one published npm package version, read from public file CDNs in order.
///
/// A 404 from a CDN means the package does not contain the file; a network failure or another
/// status asks the next CDN.
pub struct NpmFiles {
    key: String,
    name: String,
    version: String,
    sources: Vec<String>,
    timeout_ms: u64,
}

impl NpmFiles {
    /// Files of `name@version` on the given CDNs, first to last; never empty in practice.
    pub fn new(name: &str, version: &str, sources: Vec<String>, timeout_ms: u64) -> Self {
        Self {
            key: format!("npm:{name}@{version}"),
            name: name.to_string(),
            version: version.to_string(),
            sources,
            timeout_ms,
        }
    }

    /// One CDN read outcome for fallback decisions.
    async fn read_one(
        &self,
        source: &str,
        path: &str,
        max_bytes: u64,
    ) -> Result<CdnRead, DetailFailure> {
        let Some(url) = npm_file_url(source, &self.name, &self.version, path) else {
            return Ok(CdnRead::Failed(format!("{source}: unknown CDN")));
        };
        match fetch_body(&url, max_bytes, self.timeout_ms).await {
            Ok(FetchedBody::Ok(bytes)) => Ok(CdnRead::Found(bytes)),
            Ok(FetchedBody::Failed(404)) => Ok(CdnRead::Missing),
            Ok(FetchedBody::Failed(status)) => Ok(CdnRead::Failed(format!("{url}: HTTP {status}"))),
            Err(failure) => {
                if failure.reason == "network" {
                    Ok(CdnRead::Failed(failure.message))
                } else {
                    Err(failure)
                }
            }
        }
    }
}

/// One CDN answer for npm file reads.
enum CdnRead {
    Found(Vec<u8>),
    Missing,
    Failed(String),
}

#[dsh_prelude::async_trait]
impl DetailFiles for NpmFiles {
    fn key(&self) -> &str {
        &self.key
    }

    async fn read(&self, path: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, DetailFailure> {
        let mut failures: Vec<String> = Vec::new();
        for source in &self.sources {
            match self.read_one(source, path, max_bytes).await? {
                CdnRead::Found(bytes) => return Ok(Some(bytes)),
                CdnRead::Missing => return Ok(None),
                CdnRead::Failed(message) => failures.push(message),
            }
        }
        Err(DetailFailure::new("network", failures.join("; ")))
    }

    async fn readme(&self, dir: &str, max_bytes: u64) -> Result<Option<FoundFile>, DetailFailure> {
        // CDN sources cannot list a directory; the README names are tried in order.
        for name in crate::units::u099b::detail::README_NAMES {
            let path = crate::units::u099b::detail::join_path(dir, name);
            if let Some(bytes) = self.read(&path, max_bytes).await? {
                return Ok(Some(FoundFile { path, bytes }));
            }
        }
        Ok(None)
    }
}

/// A repository as single-file APIs and Git address it.
pub use crate::units::u099b::detail::RepositoryRef;

/// Which single-file API a host offers anonymously.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileApi {
    Github,
    Gitlab,
}

fn api_url(api: FileApi, repository: &RepositoryRef, ref_: &str, path: &str) -> Option<String> {
    match api {
        FileApi::Github => Some(format!(
            "https://raw.githubusercontent.com/{}/{}/{}",
            repository.project,
            percent_encoding::utf8_percent_encode(ref_, percent_encoding::NON_ALPHANUMERIC),
            encode_path(path)
        )),
        FileApi::Gitlab => {
            // The repository URL's origin keeps a self-hosted GitLab's scheme and port.
            let parsed = reqwest::Url::parse(&repository.url).ok()?;
            let origin = parsed.origin().ascii_serialization();
            Some(format!(
                "{origin}/api/v4/projects/{}/repository/files/{}/raw?ref={}",
                percent_encoding::utf8_percent_encode(
                    &repository.project,
                    percent_encoding::NON_ALPHANUMERIC
                ),
                percent_encoding::utf8_percent_encode(path, percent_encoding::NON_ALPHANUMERIC),
                percent_encoding::utf8_percent_encode(ref_, percent_encoding::NON_ALPHANUMERIC),
            ))
        }
    }
}

/// Files of one repository at a commit, or at its default branch.
///
/// Hosts with a single-file API are read through it; a missing answer is confirmed with an
/// anonymous request to the repository's smart HTTP endpoint, and a repository that needs
/// credentials, or a host without such an API, is read from the cached partial clone.
pub struct RepositoryFiles {
    key: String,
    repository: RepositoryRef,
    commit: Option<String>,
    api: Option<FileApi>,
    timeout_ms: u64,
    cache: Arc<RepositoryCache>,
}

impl RepositoryFiles {
    /// Build the files of one repository.
    pub fn new(
        repository: RepositoryRef,
        commit: Option<String>,
        timeout_ms: u64,
        gitlab_hosts: Vec<String>,
        cache: Arc<RepositoryCache>,
    ) -> Self {
        let api = if repository.host == "github.com" {
            Some(FileApi::Github)
        } else if gitlab_hosts.contains(&repository.host) {
            Some(FileApi::Gitlab)
        } else {
            None
        };
        let ref_ = commit.clone().unwrap_or_else(|| "HEAD".to_string());
        Self {
            key: format!("git:{}#{ref_}", repository.url),
            repository,
            commit,
            api,
            timeout_ms,
            cache,
        }
    }

    /// An API read: the bytes, or None for an answer that does not distinguish a missing file from
    /// a private repository.
    async fn from_api(
        &self,
        api: FileApi,
        path: &str,
        max_bytes: u64,
    ) -> Result<Option<Vec<u8>>, DetailFailure> {
        let ref_ = self.commit.clone().unwrap_or_else(|| "HEAD".to_string());
        let Some(url) = api_url(api, &self.repository, &ref_, path) else {
            return Ok(None);
        };
        match fetch_body(&url, max_bytes, self.timeout_ms).await? {
            FetchedBody::Ok(bytes) => Ok(Some(bytes)),
            FetchedBody::Failed(status) => {
                if status != 404 && status != 401 && status != 403 {
                    return Err(DetailFailure::new(
                        "network",
                        format!("{}: {path} answered HTTP {status}", self.repository.url),
                    ));
                }
                Ok(None)
            }
        }
    }
}

#[dsh_prelude::async_trait]
impl DetailFiles for RepositoryFiles {
    fn key(&self) -> &str {
        &self.key
    }

    async fn read(&self, path: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, DetailFailure> {
        if let Some(api) = self.api {
            let bytes = self.from_api(api, path, max_bytes).await?;
            if bytes.is_some()
                || self
                    .cache
                    .is_public(&self.repository.url)
                    .await
                    .unwrap_or(false)
            {
                return Ok(bytes);
            }
        }
        self.cache
            .read(
                &self.repository.url,
                self.commit.as_deref(),
                path,
                max_bytes,
            )
            .await
    }

    async fn readme(&self, dir: &str, max_bytes: u64) -> Result<Option<FoundFile>, DetailFailure> {
        if let Some(api) = self.api {
            // The first name settles most lookups; the others are worth asking only where a miss is authoritative.
            let first = &crate::units::u099b::detail::README_NAMES[..1];
            for name in first {
                let path = crate::units::u099b::detail::join_path(dir, name);
                if let Some(bytes) = self.from_api(api, &path, max_bytes).await? {
                    return Ok(Some(FoundFile { path, bytes }));
                }
            }
            if self
                .cache
                .is_public(&self.repository.url)
                .await
                .unwrap_or(false)
            {
                for name in &crate::units::u099b::detail::README_NAMES[1..] {
                    let path = crate::units::u099b::detail::join_path(dir, name);
                    if let Some(bytes) = self.from_api(api, &path, max_bytes).await? {
                        return Ok(Some(FoundFile { path, bytes }));
                    }
                }
                return Ok(None);
            }
        }
        self.cache
            .readme(&self.repository.url, self.commit.as_deref(), dir, max_bytes)
            .await
    }
}

/// Read the readme of a directory over a listing-capable source by names.
pub async fn readme_by_name(
    files: &dyn DetailFiles,
    dir: &str,
    max_bytes: u64,
    names: &[&str],
) -> Result<Option<FoundFile>, DetailFailure> {
    for name in names {
        let path = crate::units::u099b::detail::join_path(dir, name);
        if let Some(bytes) = files.read(&path, max_bytes).await? {
            return Ok(Some(FoundFile { path, bytes }));
        }
    }
    Ok(None)
}

/// An image read beside a detail document.
pub struct DetailImage {
    /// The image bytes.
    pub bytes: Vec<u8>,
    /// The image media type.
    pub media_type: String,
}

/// The shaped HTTP response of the detail-file route.
pub struct DetailImageResponse {
    /// HTTP status.
    pub status: u16,
    /// Response body bytes.
    pub body: Vec<u8>,
    /// `Content-Type` header value.
    pub content_type: String,
    /// `Cache-Control` header value.
    pub cache_control: String,
}

/// HTTP status of each detail failure.
pub fn failure_status(reason: &str) -> u16 {
    match reason {
        "too-large" => 413,
        "network" => 502,
        "denied" => 403,
        "git-unavailable" => 503,
        _ => 400,
    }
}

/// The response of the image route: the image, 404 when there is none, or the failure's status
/// with its reason as the body.
///
/// Every response carries `X-Content-Type-Options: nosniff` and a sandbox content security policy,
/// because an SVG opened directly would otherwise run scripts on the authenticated API origin;
/// only an image gets the route's cache control.
///
/// Ported from `detailImageResponse` of `packages/util/plugin-detail/src/response.ts`.
pub fn detail_image_response(
    outcome: Option<Result<DetailImage, &str>>,
    cache_control: &str,
) -> DetailImageResponse {
    let (status, body, media) = match outcome {
        Some(Ok(image)) => (200u16, image.bytes, Some(image.media_type)),
        None => (404, b"not found".to_vec(), None),
        Some(Err(reason)) => (failure_status(reason), reason.as_bytes().to_vec(), None),
    };
    DetailImageResponse {
        status,
        body,
        content_type: media.unwrap_or_else(|| "text/plain; charset=utf-8".to_string()),
        cache_control: if status == 200 {
            cache_control.to_string()
        } else {
            "no-store".to_string()
        },
    }
}

/// The constant headers every detail-file response carries beyond content type and cache control.
pub const DETAIL_IMAGE_EXTRA_HEADERS: [(&str, &str); 2] = [
    ("X-Content-Type-Options", "nosniff"),
    (
        "Content-Security-Policy",
        "sandbox; default-src 'none'; style-src 'unsafe-inline'",
    ),
];

/// The `Cache-Control` value of detail-file images: cached as long as their document's result.
pub fn detail_image_cache_control(cache_ttl_ms: u64) -> String {
    format!("private, max-age={}", cache_ttl_ms / 1000)
}
