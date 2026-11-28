//! Optional popularity metrics fetched independently of immutable package metadata.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use dsh_prelude::futures::{FutureExt as _, future::Shared};
use serde_json::{Map, Value};
use url::Url;

use super::fetchers::{FetchLimits, PUBLIC_NPM_REGISTRY};

type CountFuture = Shared<Pin<Box<dyn std::future::Future<Output = Option<u64>> + Send>>>;

fn object(entries: Vec<(&str, Value)>) -> Value {
    let mut object = Map::new();
    for (key, value) in entries {
        object.insert(key.into(), value);
    }
    Value::Object(object)
}

/// Declarations for the standardized metric definitions.
pub fn metric_declarations() -> Value {
    object(vec![
        (
            "github_stars",
            object(vec![
                (
                    "title",
                    object(vec![
                        ("en", "GitHub stars".into()),
                        ("zh", "GitHub 星标数".into()),
                    ]),
                ),
                ("order", "desc".into()),
            ]),
        ),
        (
            "npm_weekly_downloads",
            object(vec![
                (
                    "title",
                    object(vec![
                        ("en", "npm weekly downloads".into()),
                        ("zh", "npm 周下载量".into()),
                    ]),
                ),
                ("order", "desc".into()),
            ]),
        ),
    ])
}

fn encode_uri_component(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Per-run metric reader sharing requests for the same repository or package.
#[derive(Clone)]
pub struct MetricReader {
    limits: FetchLimits,
    registry: String,
    warn: Arc<dyn Fn(String) + Send + Sync>,
    github_token: Option<String>,
    requests: Arc<Mutex<HashMap<String, CountFuture>>>,
}

impl MetricReader {
    pub fn new(
        limits: FetchLimits,
        registry: String,
        warn: Arc<dyn Fn(String) + Send + Sync>,
        github_token: Option<String>,
    ) -> Self {
        Self {
            limits,
            registry,
            warn,
            github_token,
            requests: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn count(
        url: String,
        field: String,
        limits: FetchLimits,
        github_token: Option<String>,
        warn: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Option<u64> {
        let authenticated = github_token.is_some()
            && Url::parse(&url).is_ok_and(|parsed| {
                parsed.origin().ascii_serialization() == "https://api.github.com"
            });
        let client = match reqwest::Client::builder().build() {
            Ok(client) => client,
            Err(error) => {
                warn(format!("{url}: {error}; metric omitted"));
                return None;
            }
        };
        let mut request = client
            .get(&url)
            .timeout(Duration::from_millis(limits.timeout_ms));
        if authenticated && let Some(token) = github_token.as_deref() {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let value = match request.send().await {
            Ok(response) => {
                let status = response.status().as_u16();
                if !response.status().is_success() {
                    warn(format!("{url}: HTTP {status}; metric omitted"));
                    return None;
                }
                match response.json::<Value>().await {
                    Ok(value) => value,
                    Err(error) => {
                        let reason = if authenticated {
                            "GitHub metric request failed".to_owned()
                        } else {
                            error.to_string()
                        };
                        warn(format!("{url}: HTTP {status}; {reason}; metric omitted"));
                        return None;
                    }
                }
            }
            Err(error) => {
                let reason = if authenticated {
                    "GitHub metric request failed".to_owned()
                } else {
                    error.to_string()
                };
                warn(format!("{url}: {reason}; metric omitted"));
                return None;
            }
        };
        let result = value.get(&field).and_then(Value::as_f64);
        if let Some(result) = result
            && result.fract() == 0.0
            && result >= 0.0
            && result <= 9_007_199_254_740_991.0
        {
            return Some(result as u64);
        }
        warn(format!(
            "{url}: {field} must be a non-negative safe integer; metric omitted"
        ));
        None
    }

    fn shared(&self, url: String, field: String) -> CountFuture {
        let mut requests = self
            .requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(request) = requests.get(&url) {
            return request.clone();
        }
        let future: Pin<Box<dyn std::future::Future<Output = Option<u64>> + Send>> =
            Box::pin(Self::count(
                url.clone(),
                field,
                self.limits,
                self.github_token.clone(),
                self.warn.clone(),
            ));
        let request = future.shared();
        requests.insert(url, request.clone());
        request
    }

    /// Add available metrics to one generated entry, omitting failed or invalid counts.
    pub async fn read(&self, entry: Value) -> Value {
        let mut sort_keys = Map::new();
        let source = entry
            .get("versions")
            .and_then(Value::as_array)
            .and_then(|versions| versions.first())
            .and_then(|version| version.get("source"));
        let repository_url = if source
            .and_then(|source| source.get("type"))
            .and_then(Value::as_str)
            == Some("git")
        {
            source
                .and_then(|source| source.get("url"))
                .and_then(Value::as_str)
        } else {
            entry
                .get("repository")
                .and_then(|repository| repository.get("url"))
                .and_then(Value::as_str)
        };
        let repository = repository_url.and_then(|url| Url::parse(url).ok());
        if self.github_token.is_some()
            && repository.as_ref().and_then(Url::host_str) == Some("github.com")
            && let Some(repository) = repository.as_ref()
        {
            let re = regex::Regex::new(r"^/([^/]+)/([^/]+?)/?$").unwrap();
            if let Some(captures) = re.captures(repository.path()) {
                let owner = captures
                    .get(1)
                    .map(|value| value.as_str())
                    .unwrap_or_default();
                let repo = captures
                    .get(2)
                    .map(|value| value.as_str().trim_end_matches(".git"))
                    .unwrap_or_default();
                let url = format!("https://api.github.com/repos/{owner}/{repo}");
                if let Some(stars) = self.shared(url, "stargazers_count".into()).await {
                    sort_keys.insert("github_stars".into(), Value::from(stars));
                }
            }
        }
        if self.registry == PUBLIC_NPM_REGISTRY
            && entry
                .get("versions")
                .and_then(Value::as_array)
                .is_some_and(|versions| {
                    versions.iter().any(|version| {
                        version
                            .get("source")
                            .and_then(|source| source.get("type"))
                            .and_then(Value::as_str)
                            == Some("npm")
                    })
                })
        {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let encoded = encode_uri_component(name);
            let url = format!("https://api.npmjs.org/downloads/point/last-week/{encoded}");
            if let Some(downloads) = self.shared(url, "downloads".into()).await {
                sort_keys.insert("npm_weekly_downloads".into(), Value::from(downloads));
            }
        }
        if sort_keys.is_empty() {
            return entry;
        }
        let Value::Object(mut object) = entry else {
            return entry;
        };
        let mut metadata = object
            .get("metadata")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        metadata.insert("sortKeys".into(), Value::Object(sort_keys));
        object.insert("metadata".into(), Value::Object(metadata));
        Value::Object(object)
    }
}

/// Create a per-run reader.
pub fn metric_reader(
    limits: FetchLimits,
    registry: String,
    warn: Arc<dyn Fn(String) + Send + Sync>,
    github_token: Option<String>,
) -> MetricReader {
    MetricReader::new(limits, registry, warn, github_token)
}
