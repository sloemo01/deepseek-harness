//! Isolated Platform document ownership and credential-injection policy.
//!
//! Electron's `WebContentsView` does not exist in the native product. This unit
//! therefore ports the security-critical state machine exactly while keeping
//! document creation, navigation, request interception, and storage deletion
//! behind a narrow host adapter. No browser or WebView runtime is embedded in
//! this crate.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_prelude::anyhow::{bail, ensure};
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::Mutex;
use dsh_prelude::uuid::Uuid;
use sha2::{Digest, Sha256};
use url::Url;

use super::mandatory_update_policy::AccountClientMetadata;

/// Shared names for the desktop Platform bridge.
pub mod platform_ipc {
    pub const BOOTSTRAP: &str = "dsh-platform:bootstrap";
    pub const LOCALE_CHANGED: &str = "dsh-platform:locale-changed";
    pub const OPEN: &str = "dsh-platform:open";
    pub const BOUNDS: &str = "dsh-platform:bounds";
    pub const CLOSE: &str = "dsh-platform:close";
}

pub use platform_ipc as PLATFORM_IPC;

/// Resolved Platform language.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum PlatformLocale {
    #[serde(rename = "en_US")]
    EnUs,
    #[serde(rename = "zh_CN")]
    ZhCn,
}

/// Host-only credentials for an embedded Platform document; never expose through account RPC.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlatformSession {
    pub origin: String,
    pub token: String,
    pub user_id: Option<String>,
    pub embedded_page_dist: Option<String>,
    pub request_headers: Option<HashMap<String, String>>,
}

/// Bounds in desktop content coordinates, supplied by the owned application renderer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PlatformBounds {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

/// Decode the renderer rectangle before allocating a native view.
pub fn platform_bounds(value: &serde_json::Value) -> dsh_prelude::anyhow::Result<PlatformBounds> {
    ensure!(value.is_object(), "Invalid Platform bounds");
    let mut result = PlatformBounds::default();
    for key in ["x", "y", "width", "height"] {
        let number = value[key].as_f64();
        ensure!(
            number.is_some_and(|number| number.is_finite() && (0. ..=100_000.).contains(&number)),
            "Invalid Platform bounds"
        );
        let rounded = number.expect("checked").round() as i64;
        match key {
            "x" => result.x = rounded,
            "y" => result.y = rounded,
            "width" => result.width = rounded,
            _ => result.height = rounded,
        }
    }
    Ok(result)
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Account-scoped persistent partition, or a unique disposable partition when
/// the issuer account id has not yet been established.
pub fn platform_partition(account: &PlatformSession) -> String {
    match &account.user_id {
        None => format!("dsh-platform-{}", Uuid::new_v4()),
        Some(user_id) => format!(
            "persist:dsh-platform-{}",
            sha256_hex(
                &serde_json::to_string(&serde_json::json!([account.origin.clone(), user_id]))
                    .expect("partition serialization")
            )
        ),
    }
}

/// Merge Cookie header pairs by case-sensitive name, retaining unrelated cookies.
pub fn merge_platform_cookies(base: &str, replacement: &str) -> String {
    let mut order = Vec::<String>::new();
    let mut cookies = HashMap::<String, String>::new();
    for header in [base, replacement] {
        for pair in header.split(';') {
            let Some(separator) = pair.find('=') else {
                continue;
            };
            if separator < 1 {
                continue;
            }
            let name = pair[..separator].trim().to_owned();
            if name.is_empty() {
                continue;
            }
            if !cookies.contains_key(&name) {
                order.push(name.clone());
            }
            cookies.insert(name, pair[separator + 1..].trim().to_owned());
        }
    }
    order
        .into_iter()
        .filter_map(|name| cookies.get(&name).map(|value| format!("{name}={value}")))
        .collect::<Vec<_>>()
        .join("; ")
}

fn platform_wire_locale(locale: &str) -> PlatformLocale {
    if locale
        .to_ascii_lowercase()
        .split(['-', '_'])
        .next()
        .is_some_and(|language| language == "zh")
    {
        PlatformLocale::ZhCn
    } else {
        PlatformLocale::EnUs
    }
}

/// Build the Platform client identity headers for one call.
pub fn platform_client_headers(
    platform: Option<&str>,
    client: &AccountClientMetadata,
) -> HashMap<String, String> {
    let mut headers = HashMap::new();
    headers.insert("x-client-bundle-id".to_owned(), String::new());
    headers.insert(
        "x-client-platform".to_owned(),
        match platform {
            Some("win32") => "desktop-win".to_owned(),
            Some("darwin") => "desktop-mac".to_owned(),
            _ => "web".to_owned(),
        },
    );
    headers.insert("x-client-version".to_owned(), client.version.clone());
    headers.insert(
        "x-client-locale".to_owned(),
        match platform_wire_locale(&client.locale) {
            PlatformLocale::EnUs => "en_US",
            PlatformLocale::ZhCn => "zh_CN",
        }
        .to_owned(),
    );
    headers.insert(
        "x-client-timezone-offset".to_owned(),
        client.timezone_offset_seconds.to_string(),
    );
    headers
}

/// Result of the exact `onBeforeSendHeaders` credential policy.
pub fn platform_request_headers(
    url: &str,
    request_headers: &HashMap<String, String>,
    account_origin: &str,
    deployment_headers: &HashMap<String, String>,
    client_headers: &HashMap<String, String>,
    redirected_after_injection: bool,
) -> (HashMap<String, String>, bool) {
    let mut headers = request_headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
        .collect::<HashMap<_, _>>();
    let same_origin = Url::parse(url)
        .ok()
        .and_then(|url| {
            Url::parse(account_origin)
                .ok()
                .map(|origin| url.origin() == origin.origin())
        })
        .unwrap_or(false);
    if same_origin {
        let injected_names = deployment_headers
            .keys()
            .chain(client_headers.keys())
            .map(|name| name.to_ascii_lowercase())
            .collect::<HashSet<_>>();
        let cookie = headers.get("cookie").cloned().unwrap_or_default();
        let mut injected = deployment_headers.clone();
        injected.extend(
            client_headers
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
        for (name, value) in &injected {
            headers.insert(name.to_ascii_lowercase(), value.clone());
        }
        if let Some(injected_cookie) = injected
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("cookie"))
            .map(|(_, value)| value.clone())
        {
            headers.insert(
                "cookie".to_owned(),
                merge_platform_cookies(&cookie, &injected_cookie),
            );
        }
        let _ = injected_names;
        (headers, true)
    } else if redirected_after_injection {
        let injected_names = deployment_headers
            .keys()
            .chain(client_headers.keys())
            .map(|name| name.to_ascii_lowercase())
            .collect::<HashSet<_>>();
        headers.retain(|name, _| !injected_names.contains(&name.to_ascii_lowercase()));
        (headers, false)
    } else {
        (headers, false)
    }
}

/// External payment and documentation pages may open only as credential-free HTTPS.
pub fn external_platform_destination(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
    })
}

/// Main-frame navigation is confined to the exact account origin and never carries credentials.
pub fn allowed_platform_navigation(url: &str, account_origin: &str) -> bool {
    let (Ok(url), Ok(origin)) = (Url::parse(url), Url::parse(account_origin)) else {
        return false;
    };
    url.origin() == origin.origin() && url.username().is_empty() && url.password().is_none()
}

/// Construct the exact page URL loaded for a supported embedded page.
pub fn platform_page_url(
    account: &PlatformSession,
    page: PlatformPage,
) -> dsh_prelude::anyhow::Result<Url> {
    let mut url = Url::parse(&account.origin)?.join(match page {
        PlatformPage::Usage => "/usage",
        PlatformPage::TopUp => "/top_up",
    })?;
    if let Some(dist) = &account.embedded_page_dist {
        url.query_pairs_mut().append_pair("dist", dist);
    }
    Ok(url)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlatformPage {
    Usage,
    TopUp,
}

/// Identity supplied by the native host for bootstrap validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlatformSender {
    pub contents_id: u64,
    pub frame_id: u64,
    pub frame_url: String,
    pub is_main_frame: bool,
}

/// Narrow native-document operations formerly supplied by Electron.
#[async_trait]
pub trait PlatformDocumentHost: Send + Sync {
    async fn create(
        &self,
        partition: &str,
        preload: &str,
        additional_argument: &str,
    ) -> dsh_prelude::anyhow::Result<u64>;
    async fn set_bounds(
        &self,
        document: u64,
        bounds: PlatformBounds,
    ) -> dsh_prelude::anyhow::Result<()>;
    async fn load_url(&self, document: u64, url: &Url) -> dsh_prelude::anyhow::Result<()>;
    async fn set_visible(&self, document: u64, visible: bool) -> dsh_prelude::anyhow::Result<()>;
    async fn close(&self, document: u64) -> dsh_prelude::anyhow::Result<()>;
    async fn clean_storage(
        &self,
        partition: &str,
        persistent: bool,
    ) -> dsh_prelude::anyhow::Result<()>;
    async fn send_locale(
        &self,
        document: u64,
        locale: PlatformLocale,
    ) -> dsh_prelude::anyhow::Result<()>;
    fn main_frame_id(&self, document: u64) -> Option<u64>;
}

struct ViewState {
    account: Option<PlatformSession>,
    document: Option<u64>,
    generation: u64,
    disposed: bool,
}

/// Native view and its credential snapshot are discarded together.
pub struct DesktopPlatformView<H, Locale, Blocked>
where
    H: PlatformDocumentHost,
    Locale: Fn() -> PlatformLocale + Send + Sync,
    Blocked: Fn() -> bool + Send + Sync,
{
    host: Arc<H>,
    preload: String,
    get_locale: Locale,
    blocked: Blocked,
    state: Mutex<ViewState>,
}

impl<H, Locale, Blocked> DesktopPlatformView<H, Locale, Blocked>
where
    H: PlatformDocumentHost,
    Locale: Fn() -> PlatformLocale + Send + Sync,
    Blocked: Fn() -> bool + Send + Sync,
{
    pub fn new(host: Arc<H>, preload: String, get_locale: Locale, blocked: Blocked) -> Self {
        Self {
            host,
            preload,
            get_locale,
            blocked,
            state: Mutex::new(ViewState {
                account: None,
                document: None,
                generation: 0,
                disposed: false,
            }),
        }
    }

    /// Install the next private Host credentials; identity enrichment preserves
    /// an already open temporary document only under the oracle's exact equality rules.
    pub async fn set_session(&self, next: Option<PlatformSession>) {
        let replace = {
            let state = self.state.lock().await;
            match (&state.account, &next) {
                (Some(current), Some(next))
                    if current.token == next.token
                        && current.origin == next.origin
                        && current.embedded_page_dist == next.embedded_page_dist
                        && current.request_headers == next.request_headers
                        && (current.user_id == next.user_id || current.user_id.is_none()) =>
                {
                    false
                }
                (None, None) => false,
                _ => true,
            }
        };
        if replace {
            self.close().await;
        }
        self.state.lock().await.account = next;
    }

    /// Open account-scoped persistent storage or temporary storage.
    pub async fn open(
        &self,
        page: PlatformPage,
        bounds: PlatformBounds,
    ) -> dsh_prelude::anyhow::Result<()> {
        let (account, generation) = {
            let mut state = self.state.lock().await;
            ensure!(!state.disposed, "Platform view disposed");
            ensure!(!(self.blocked)(), "Platform view blocked by update prompt");
            state.generation += 1;
            let generation = state.generation;
            state.document = None;
            let Some(account) = state.account.clone() else {
                bail!("Platform account unavailable");
            };
            (account, generation)
        };
        let partition = platform_partition(&account);
        let persistent = account.user_id.is_some();
        self.host.clean_storage(&partition, persistent).await?;
        {
            let state = self.state.lock().await;
            if state.generation != generation {
                return Ok(());
            }
        }
        ensure!(!(self.blocked)(), "Platform view blocked by update prompt");
        let document = self
            .host
            .create(
                &partition,
                &self.preload,
                &format!("--dsh-platform-origin={}", account.origin),
            )
            .await?;
        self.state.lock().await.document = Some(document);
        self.host.set_visible(document, false).await?;
        self.host.set_bounds(document, bounds).await?;
        let url = platform_page_url(&account, page)?;
        let load = self.host.load_url(document, &url).await;
        if let Err(error) = load {
            let aborted = error.to_string().contains("ERR_ABORTED");
            if !aborted {
                let mut state = self.state.lock().await;
                if state.generation == generation && state.document == Some(document) {
                    state.document = None;
                    state.generation += 1;
                }
                drop(state);
                self.host.close(document).await?;
                return Err(error);
            }
        }
        let current = self.state.lock().await;
        if current.generation == generation && current.document == Some(document) {
            drop(current);
            self.host.set_visible(document, true).await?;
        }
        Ok(())
    }

    pub async fn set_bounds(&self, bounds: PlatformBounds) -> dsh_prelude::anyhow::Result<()> {
        let document = self.state.lock().await.document;
        if let Some(document) = document {
            self.host.set_bounds(document, bounds).await?;
        }
        Ok(())
    }

    /// Return prepared credentials and resolved language only to the current Platform main frame.
    pub async fn bootstrap(
        &self,
        sender: &PlatformSender,
    ) -> dsh_prelude::anyhow::Result<(String, String, PlatformLocale)> {
        let state = self.state.lock().await;
        let (Some(document), Some(account)) = (state.document, &state.account) else {
            bail!("Rejected Platform bootstrap");
        };
        let valid = sender.contents_id == document
            && sender.is_main_frame
            && self.host.main_frame_id(document) == Some(sender.frame_id)
            && Url::parse(&sender.frame_url)
                .ok()
                .and_then(|frame| {
                    Url::parse(&account.origin)
                        .ok()
                        .map(|origin| frame.origin() == origin.origin())
                })
                .unwrap_or(false);
        ensure!(valid, "Rejected Platform bootstrap");
        Ok((
            account.origin.clone(),
            account.token.clone(),
            (self.get_locale)(),
        ))
    }

    /// Notify the current document after the Desktop language changes.
    pub async fn notify_locale_changed(&self) -> dsh_prelude::anyhow::Result<()> {
        if let Some(document) = self.state.lock().await.document {
            self.host.send_locale(document, (self.get_locale)()).await?;
        }
        Ok(())
    }

    /// Destroy the document and clear authentication; account-scoped page preferences survive reopening.
    pub async fn close(&self) {
        let document = {
            let mut state = self.state.lock().await;
            state.generation += 1;
            state.document.take()
        };
        if let Some(document) = document {
            let _ = self.host.set_visible(document, false).await;
            let _ = self.host.close(document).await;
        }
    }

    /// Stop accepting documents and release the current document.
    pub async fn dispose(&self) {
        self.state.lock().await.disposed = true;
        self.state.lock().await.account = None;
        self.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn bounds_are_finite_nonnegative_and_rounded() {
        assert_eq!(
            platform_bounds(&json!({"x":1.4,"y":2.5,"width":3.6,"height":4})).unwrap(),
            PlatformBounds {
                x: 1,
                y: 3,
                width: 4,
                height: 4
            }
        );
        assert!(platform_bounds(&json!({"x":-1,"y":0,"width":0,"height":0})).is_err());
        assert!(platform_bounds(&json!({"x":100001,"y":0,"width":0,"height":0})).is_err());
    }

    #[test]
    fn cookie_merge_retains_order_and_overrides_names() {
        assert_eq!(
            merge_platform_cookies("a=1; b=old; c=3", "b=new; d=4"),
            "a=1; b=new; c=3; d=4"
        );
    }

    #[test]
    fn cross_origin_redirect_strips_injected_headers() {
        let mut deployment = HashMap::new();
        deployment.insert("x-secret".to_owned(), "value".to_owned());
        let client = HashMap::new();
        let mut request = HashMap::new();
        request.insert("X-Secret".to_owned(), "value".to_owned());
        request.insert("other".to_owned(), "kept".to_owned());
        let (headers, injected) = platform_request_headers(
            "https://other.example/",
            &request,
            "https://platform.example",
            &deployment,
            &client,
            true,
        );
        assert!(!injected);
        assert!(!headers.contains_key("x-secret"));
        assert_eq!(headers.get("other").map(String::as_str), Some("kept"));
    }
}
