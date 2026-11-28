//! Mandatory-update policy, independent of local business traffic and updater artifacts.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_prelude::anyhow::{bail, ensure};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::sync::{Mutex, Notify};
use dsh_prelude::{async_trait, tokio};
use url::Url;

/// Installed release identity; no field is supplied by a renderer.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopPolicyIdentity {
    pub platform: String,
    pub bundled_dsh_version: String,
    pub arch: String,
    pub channel: String,
}

/// Validated deployment choices.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopPolicyConfig {
    pub origin: String,
    pub allowed_page_origins: Vec<String>,
    pub allowed_auth_origins: Vec<String>,
    pub interval_ms: u64,
    pub timeout_ms: u64,
    pub max_backoff_ms: u64,
    pub jitter: f64,
    pub authentication: PolicyAuthentication,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum PolicyAuthentication {
    Anonymous,
    FeishuTest,
}

/// A known block survives transport and parsing failures, but not a fresh no-force success.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopPolicyState {
    pub blocking: bool,
    pub checking: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<PolicyStateError>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum PolicyStateError {
    Unavailable,
    AuthenticationRequired,
}

/// Client identity sampled for every check.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountClientMetadata {
    pub version: String,
    pub locale: String,
    pub timezone_offset_seconds: i64,
}

fn credential_free(url: &Url) -> bool {
    url.username().is_empty() && url.password().is_none() && url.host().is_some()
}

fn origin(value: &Value, local: bool) -> dsh_prelude::anyhow::Result<String> {
    let input = value
        .as_str()
        .ok_or_else(|| dsh_prelude::anyhow::anyhow!("desktop policy: origin must be a URL"))?;
    let url = Url::parse(input)?;
    let secure = url.scheme() == "https"
        || (local && url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    ensure!(
        secure
            && credential_free(&url)
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none(),
        "desktop policy: expected an HTTPS origin without credentials, path, query, or fragment"
    );
    Ok(url.origin().ascii_serialization())
}

fn duration(fields: &Value, key: &str, fallback: u64) -> dsh_prelude::anyhow::Result<u64> {
    let value = fields.get(key).filter(|value| !value.is_null());
    let duration = match value {
        None => fallback,
        Some(value) => value.as_u64().ok_or_else(|| {
            dsh_prelude::anyhow::anyhow!(
                "desktop policy: {key} must be an integer from 1000 through 2147483647"
            )
        })?,
    };
    ensure!(
        (1_000..=2_147_483_647).contains(&duration),
        "desktop policy: {key} must be an integer from 1000 through 2147483647"
    );
    Ok(duration)
}

/// Resolve deployment JSON without guessing a production service or download destination.
pub fn resolve_desktop_policy_config(
    input: Option<&Value>,
    allow_loopback: bool,
) -> dsh_prelude::anyhow::Result<Option<DesktopPolicyConfig>> {
    let Some(input) = input else {
        return Ok(None);
    };
    ensure!(
        input.is_object()
            && input["allowedPageOrigins"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty()),
        "desktop policy: configure origin and a nonempty allowedPageOrigins list"
    );
    let interval_ms = duration(input, "intervalMs", 600_000)?;
    let max_backoff_ms = duration(input, "maxBackoffMs", 3_600_000)?;
    let timeout_ms = duration(input, "timeoutMs", 15_000)?;
    let jitter = match input.get("jitter").filter(|value| !value.is_null()) {
        None => 0.2,
        Some(value) => value.as_f64().ok_or_else(|| {
            dsh_prelude::anyhow::anyhow!("desktop policy: jitter must be numeric")
        })?,
    };
    let authentication = match input.get("authentication").and_then(|value| value.as_str()) {
        None | Some("anonymous") => PolicyAuthentication::Anonymous,
        Some("feishu-test") => PolicyAuthentication::FeishuTest,
        _ => bail!("desktop policy: authentication must be anonymous or feishu-test"),
    };
    let auth_origins_value = input.get("allowedAuthOrigins");
    if authentication == PolicyAuthentication::FeishuTest {
        ensure!(
            auth_origins_value
                .and_then(|value| value.as_array())
                .is_some_and(|rows| !rows.is_empty()),
            "desktop policy: test authentication requires nonempty allowedAuthOrigins"
        );
    }
    if authentication == PolicyAuthentication::Anonymous && auth_origins_value.is_some() {
        bail!("desktop policy: anonymous policy must not configure allowedAuthOrigins");
    }
    ensure!(
        (0. ..=1.).contains(&jitter) && max_backoff_ms >= interval_ms,
        "desktop policy: jitter must be in [0, 1] and maxBackoffMs must cover intervalMs"
    );
    let allowed_page_origins = input["allowedPageOrigins"]
        .as_array()
        .expect("checked")
        .iter()
        .map(|item| origin(item, false))
        .collect::<Result<Vec<_>, _>>()?;
    let allowed_auth_origins = if authentication == PolicyAuthentication::FeishuTest {
        auth_origins_value
            .and_then(|value| value.as_array())
            .expect("checked")
            .iter()
            .map(|item| origin(item, false))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    Ok(Some(DesktopPolicyConfig {
        origin: origin(
            input.get("origin").unwrap_or(&Value::Null),
            authentication == PolicyAuthentication::Anonymous && allow_loopback,
        )?,
        allowed_page_origins,
        allowed_auth_origins,
        interval_ms,
        timeout_ms,
        max_backoff_ms,
        jitter,
        authentication,
    }))
}

/// Validate the fallback page immediately before browser or clipboard use.
pub fn desktop_policy_page(value: &Value, allowed_origins: &[String]) -> Option<String> {
    let input = value.as_str()?;
    if input.encode_utf16().count() > 2048 {
        return None;
    }
    let url = Url::parse(input).ok()?;
    (url.scheme() == "https"
        && credential_free(&url)
        && allowed_origins.contains(&url.origin().ascii_serialization()))
    .then(|| url.to_string())
}

fn text(value: &Value, limit: usize) -> Option<String> {
    value
        .as_str()
        .filter(|value| !value.trim().is_empty() && value.encode_utf16().count() <= limit)
        .map(str::to_owned)
}

/// Parse one flattened Platform decision. Any other shape is a protocol failure,
/// never permission to clear a known block.
pub fn parse_policy(
    body: &Value,
    ok: bool,
    config: &DesktopPolicyConfig,
) -> dsh_prelude::anyhow::Result<DesktopPolicyState> {
    let data = &body["data"];
    if body["code"].as_i64() == Some(40005) {
        let content = &data["show_content"];
        return Ok(DesktopPolicyState {
            blocking: true,
            checking: false,
            title: text(&content["title"], 256),
            detail: text(&content["detail"], 16_384),
            page: desktop_policy_page(&data["desktop_app_link"], &config.allowed_page_origins),
            error: None,
        });
    }
    if ok
        && body["code"].as_i64() == Some(0)
        && data["biz_code"].as_i64() == Some(0)
        && data.get("biz_data") == Some(&Value::Null)
    {
        return Ok(DesktopPolicyState {
            blocking: false,
            checking: false,
            ..DesktopPolicyState::default()
        });
    }
    bail!("desktop policy: response does not contain a valid mandatory or no-force decision")
}

/// Network boundary response; tests and the production HTTP adapter share one shape.
#[derive(Clone, Debug)]
pub struct PolicyResponse {
    pub status: u16,
    pub body: Value,
}

#[async_trait]
pub trait PolicyRequest: Send + Sync {
    async fn request(
        &self,
        url: Url,
        headers: HashMap<String, String>,
        include_credentials: bool,
        timeout: Duration,
    ) -> dsh_prelude::anyhow::Result<PolicyResponse>;
}

/// Production HTTP transport using reqwest. Redirects are errors and credentials
/// are included only for the explicit test-authentication deployment mode.
pub struct ReqwestPolicyRequest {
    client: reqwest::Client,
}

impl Default for ReqwestPolicyRequest {
    fn default() -> Self {
        Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("reqwest client construction"),
        }
    }
}

#[async_trait]
impl PolicyRequest for ReqwestPolicyRequest {
    async fn request(
        &self,
        url: Url,
        headers: HashMap<String, String>,
        include_credentials: bool,
        timeout: Duration,
    ) -> dsh_prelude::anyhow::Result<PolicyResponse> {
        let mut request = self.client.get(url).timeout(timeout);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        // reqwest has no browser-style credential mode. `include_credentials`
        // remains part of the explicit deployment contract and is consumed by
        // test-authentication adapters that carry deployment cookies.
        let _ = include_credentials;
        let response = request.send().await?;
        let status = response.status().as_u16();
        let body = response.json::<Value>().await?;
        Ok(PolicyResponse { status, body })
    }
}

fn valid_semver(value: &str) -> bool {
    semver::Version::parse(value.strip_prefix('v').unwrap_or(value)).is_ok()
}

fn platform_wire_locale(locale: &str) -> &'static str {
    if locale
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .is_some_and(|language| language == "zh")
    {
        "zh_CN"
    } else {
        "en_US"
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

struct PolicyInner {
    current: DesktopPolicyState,
    disposed: bool,
    failures: u32,
    next_check: u64,
    generation: u64,
    pending: Option<(u64, String)>,
}

/// Owns one installed-client context, its in-flight request, and polling decisions.
pub struct DesktopMandatoryUpdatePolicy<R, C, P, Random>
where
    R: PolicyRequest,
    C: Fn() -> AccountClientMetadata + Send + Sync,
    P: Fn(DesktopPolicyState) + Send + Sync,
    Random: Fn() -> f64 + Send + Sync,
{
    config: DesktopPolicyConfig,
    identity: Arc<dyn Fn() -> DesktopPolicyIdentity + Send + Sync>,
    publish: P,
    request: R,
    client: C,
    random: Random,
    inner: Mutex<PolicyInner>,
    completed: Notify,
}

impl<R, C, P, Random> DesktopMandatoryUpdatePolicy<R, C, P, Random>
where
    R: PolicyRequest,
    C: Fn() -> AccountClientMetadata + Send + Sync,
    P: Fn(DesktopPolicyState) + Send + Sync,
    Random: Fn() -> f64 + Send + Sync,
{
    pub fn new(
        config: DesktopPolicyConfig,
        identity: impl Fn() -> DesktopPolicyIdentity + Send + Sync + 'static,
        publish: P,
        request: R,
        client: C,
        random: Random,
    ) -> dsh_prelude::anyhow::Result<Self> {
        let initial_identity = identity();
        ensure!(
            valid_semver(&(client)().version)
                && valid_semver(&initial_identity.bundled_dsh_version)
                && !(initial_identity.platform == "win32" && initial_identity.arch != "x64"),
            "desktop policy: invalid installed client identity"
        );
        Ok(Self {
            config,
            identity: Arc::new(identity),
            publish,
            request,
            client,
            random,
            inner: Mutex::new(PolicyInner {
                current: DesktopPolicyState::default(),
                disposed: false,
                failures: 0,
                next_check: 0,
                generation: 0,
                pending: None,
            }),
            completed: Notify::new(),
        })
    }

    fn request_headers(&self, channel: &str) -> HashMap<String, String> {
        let identity = (self.identity)();
        let client = (self.client)();
        let mut headers = HashMap::new();
        headers.insert("x-client-bundle-id".to_owned(), String::new());
        headers.insert(
            "x-client-platform".to_owned(),
            if identity.platform == "win32" {
                "desktop-win".to_owned()
            } else {
                "desktop-mac".to_owned()
            },
        );
        headers.insert("x-client-version".to_owned(), client.version);
        headers.insert(
            "x-client-locale".to_owned(),
            platform_wire_locale(&client.locale).to_owned(),
        );
        headers.insert(
            "x-client-timezone-offset".to_owned(),
            client.timezone_offset_seconds.to_string(),
        );
        headers.insert("x-client-arch".to_owned(), identity.arch);
        headers.insert("x-client-update-channel".to_owned(), channel.to_owned());
        headers.insert(
            "x-client-bundled-dsh-version".to_owned(),
            identity.bundled_dsh_version,
        );
        headers
    }

    /// Latest policy; failures never erase a known mandatory decision.
    pub async fn state(&self) -> DesktopPolicyState {
        self.inner.lock().await.current.clone()
    }

    fn publish(&self, state: &DesktopPolicyState) {
        (self.publish)(state.clone());
    }

    /// Check immediately when manual, otherwise only when due. Concurrent callers
    /// for the same channel join the active decision; a channel switch waits for
    /// settlement and then performs a new check, matching the oracle.
    pub async fn check(
        &self,
        scenario: &str,
        manual: bool,
    ) -> dsh_prelude::anyhow::Result<DesktopPolicyState> {
        let mut restart_after_join = false;
        let (generation, channel) = loop {
            let mut inner = self.inner.lock().await;
            if inner.disposed {
                bail!("desktop policy: disposed");
            }
            let identity = (self.identity)();
            if let Some((pending_generation, pending_channel)) = &inner.pending {
                let join_generation = *pending_generation;
                let same_channel = *pending_channel == identity.channel;
                drop(inner);
                self.completed.notified().await;
                if same_channel {
                    return Ok(self.inner.lock().await.current.clone());
                }
                restart_after_join = true;
                continue;
            }
            if !manual && !restart_after_join && now_ms() < inner.next_check {
                return Ok(inner.current.clone());
            }
            inner.generation += 1;
            let generation = inner.generation;
            inner.pending = Some((generation, identity.channel.clone()));
            inner.current.checking = true;
            let state = inner.current.clone();
            drop(inner);
            self.publish(&state);
            break (generation, identity.channel);
        };

        let mut url = Url::parse(&self.config.origin)?.join("/api/v0/check_client_update")?;
        url.query_pairs_mut().append_pair("scenario", scenario);
        let headers = self.request_headers(&channel);
        let result = self
            .request
            .request(
                url,
                headers,
                self.config.authentication == PolicyAuthentication::FeishuTest,
                Duration::from_millis(self.config.timeout_ms),
            )
            .await;

        let final_state = {
            let mut inner = self.inner.lock().await;
            if inner
                .pending
                .as_ref()
                .is_none_or(|(current, _)| *current != generation)
            {
                inner.current.clone()
            } else {
                inner.pending = None;
                let mut failures = inner.failures;
                let next = match result {
                    Ok(response) => {
                        let unauthenticated = self.config.authentication
                            == PolicyAuthentication::FeishuTest
                            && response.status == 401
                            && response.body["error"]["code"].as_str() == Some("UNAUTHENTICATED");
                        if unauthenticated {
                            failures += 1;
                            let mut state = inner.current.clone();
                            state.checking = false;
                            state.error = Some(PolicyStateError::AuthenticationRequired);
                            state
                        } else {
                            match parse_policy(
                                &response.body,
                                (200..300).contains(&response.status),
                                &self.config,
                            ) {
                                Ok(state) => {
                                    failures = 0;
                                    state
                                }
                                Err(_) => {
                                    failures += 1;
                                    let mut state = inner.current.clone();
                                    state.checking = false;
                                    state.error = Some(PolicyStateError::Unavailable);
                                    state
                                }
                            }
                        }
                    }
                    Err(_) => {
                        failures += 1;
                        let mut state = inner.current.clone();
                        state.checking = false;
                        state.error = Some(PolicyStateError::Unavailable);
                        state
                    }
                };
                if !inner.disposed {
                    inner.failures = failures;
                    inner.current = next.clone();
                    let exponent = failures.min(20);
                    let base = self
                        .config
                        .interval_ms
                        .saturating_mul(1_u64.checked_shl(exponent).unwrap_or(u64::MAX))
                        .min(self.config.max_backoff_ms);
                    let jittered = (base as f64
                        * (1. + (self.random)().clamp(0., 1.) * self.config.jitter))
                        .round();
                    let delay = (jittered as u64).min(self.config.max_backoff_ms);
                    inner.next_check = now_ms().saturating_add(delay);
                }
                next
            }
        };
        if !self.inner.lock().await.disposed {
            self.publish(&final_state);
        }
        self.completed.notify_waiters();
        Ok(final_state)
    }

    /// Run automatic periodic checks for the life of this policy. The host owns
    /// the task handle; disposal also ends the sleeper at the next wakeup.
    pub fn spawn_periodic(self: &Arc<Self>, scenario: String) -> tokio::task::JoinHandle<()>
    where
        R: 'static,
        C: 'static,
        P: 'static,
        Random: 'static,
    {
        let policy = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let (disposed, delay) = {
                    let inner = policy.inner.lock().await;
                    (inner.disposed, inner.next_check.saturating_sub(now_ms()))
                };
                if disposed {
                    break;
                }
                if delay > 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                if policy.inner.lock().await.disposed {
                    break;
                }
                if policy.check(&scenario, false).await.is_err() {
                    break;
                }
            }
        })
    }

    /// Abort owned scheduling state and suppress late publications.
    pub async fn dispose(&self) {
        let mut inner = self.inner.lock().await;
        inner.disposed = true;
        inner.pending = None;
        drop(inner);
        self.completed.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn config_validation_matches_deployment_rules() {
        let config = resolve_desktop_policy_config(
            Some(&json!({"origin":"https://policy.example","allowedPageOrigins":["https://updates.example"]})),
            false,
        )
        .unwrap()
        .unwrap();
        assert_eq!(config.interval_ms, 600_000);
        assert_eq!(config.authentication, PolicyAuthentication::Anonymous);
        assert!(resolve_desktop_policy_config(
            Some(&json!({"origin":"http://policy.example","allowedPageOrigins":["https://updates.example"]})),
            false,
        )
        .is_err());
    }

    #[test]
    fn parse_force_and_no_force_decisions() {
        let config = resolve_desktop_policy_config(
            Some(&json!({"origin":"https://policy.example","allowedPageOrigins":["https://updates.example"]})),
            false,
        )
        .unwrap()
        .unwrap();
        let force = parse_policy(
            &json!({"code":40005,"data":{"show_content":{"title":"Update","detail":"Required"},"desktop_app_link":"https://updates.example/app"}}),
            false,
            &config,
        )
        .unwrap();
        assert!(force.blocking);
        assert_eq!(force.page.as_deref(), Some("https://updates.example/app"));
        assert!(
            !parse_policy(
                &json!({"code":0,"data":{"biz_code":0,"biz_data":null}}),
                true,
                &config,
            )
            .unwrap()
            .blocking
        );
        assert!(
            parse_policy(
                &json!({"code":0,"data":{"biz_code":1,"biz_data":null}}),
                true,
                &config
            )
            .is_err()
        );
    }
}
