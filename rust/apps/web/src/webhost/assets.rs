//! Static Rust/WASM dist composition through the integrated fallback owner.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, Request, Response, StatusCode};
use dsh_client_web::webclient::{
    BootConfig, BootConfigError, DEFAULT_API_BASE, DEFAULT_ASSET_BASE,
    parse_initial_route_location, render_boot_config_element,
};
use dsh_host_frontend_static::units::u009b::{
    AbortSignal, AuthRequirement, Config as StaticConfig, FallbackResource, IndexRenderer, Method,
    NeverAbort, PeerScope as StaticPeerScope, ServeError, StaticRequest,
};
use dsh_host_webserver::units::u007c::{
    IndexInjection, IndexInjectionPlacement, RegistrationGuard, WebAuthPolicy,
    WebAuthenticationRule, WebPeer, WebResourceRequest, WebServer, resource,
};
use serde::{Deserialize, Serialize};
use url::Url;

use super::WebHostState;

/// Installed fallback seat and resource facade.
pub struct InstalledAssetService {
    pub service: Arc<AssetService>,
    pub seat: RegistrationGuard,
}

/// Static fallback facade. The file protocol remains owned by
/// `dsh-host-frontend-static`; this service only adapts it to the integrated
/// webserver's resource closure and keeps its registration seat alive.
pub struct AssetService {
    fallback: FallbackResource,
    webserver: Arc<WebServer>,
}

struct StaticPeer(WebPeer);

impl StaticPeerScope for StaticPeer {
    fn is_disposed(&self) -> bool {
        self.0.signal.is_cancelled()
    }
}

struct WebIndexRenderer {
    webserver: Arc<WebServer>,
}

impl IndexRenderer<StaticPeer> for WebIndexRenderer {
    fn render_index(
        &self,
        html: &str,
        peer: &StaticPeer,
    ) -> Result<String, dsh_prelude::anyhow::Error> {
        Ok(self.webserver.render_index(html, &peer.0))
    }
}

struct RequestAbort {
    token: Option<tokio_util::sync::CancellationToken>,
}

impl AbortSignal for RequestAbort {
    fn is_aborted(&self) -> bool {
        self.token
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
    }
}

fn placeholder_url(target: &str) -> Result<Url, ServeError> {
    if target.starts_with("http://") || target.starts_with("https://") {
        Url::parse(target).map_err(|_| ServeError::MalformedPathEscape)
    } else {
        let path = if target.starts_with('/') {
            target.to_owned()
        } else {
            format!("/{target}")
        };
        Url::parse(&format!("http://web.invalid{path}"))
            .map_err(|_| ServeError::MalformedPathEscape)
    }
}

fn static_request(request: &WebResourceRequest) -> Result<StaticRequest, ServeError> {
    Ok(StaticRequest {
        method: Method::new(&request.method),
        url: placeholder_url(&request.url)?,
        headers: request.headers.clone(),
    })
}

fn serve_error_response(error: ServeError) -> dsh_host_webserver::units::u007c::WebResponse {
    let status = match error {
        ServeError::MalformedPathEscape => 400,
        ServeError::RequestAborted | ServeError::PeerDisposed => 499,
        ServeError::Render(_) | ServeError::Io(_) => 500,
    };
    dsh_host_webserver::units::u007c::WebResponse::empty(status)
}

impl AssetService {
    /// Install the sole fallback seat. The selector is the static owner's
    /// exact authentication classification; asset bytes and index rendering
    /// likewise remain in that owner.
    pub fn install(
        webserver: Arc<WebServer>,
        dist_index: String,
    ) -> Result<InstalledAssetService, String> {
        let fallback = FallbackResource::new(StaticConfig { dist_index });
        let service = Arc::new(Self {
            fallback: fallback.clone(),
            webserver: webserver.clone(),
        });
        let selector = {
            let fallback = fallback.clone();
            std::sync::Arc::new(
                move |request: &dsh_host_webserver::units::u007c::WebAuthRequest| {
                    let Ok(url) = placeholder_url(&request.url) else {
                        return WebAuthPolicy::Deny;
                    };
                    match fallback.authorization(&url) {
                        Ok(AuthRequirement::Required) => WebAuthPolicy::Required,
                        Ok(AuthRequirement::Anonymous) => WebAuthPolicy::Anonymous,
                        Err(_) => WebAuthPolicy::Deny,
                    }
                },
            )
        };
        let resource_service = service.clone();
        let resource = resource(move |request, peer| {
            let service = resource_service.clone();
            async move { service.serve_web(request, peer).await }
        });
        let seat = webserver
            .register_fallback(resource, WebAuthenticationRule::Selector(selector))
            .map_err(|error| error.to_string())?;
        Ok(InstalledAssetService { service, seat })
    }

    pub fn authorization_for(&self, target: &str) -> Result<AuthRequirement, ServeError> {
        self.fallback.authorization(&placeholder_url(target)?)
    }

    async fn serve_web(
        &self,
        request: WebResourceRequest,
        peer: Option<WebPeer>,
    ) -> dsh_host_webserver::units::u007c::WebResponse {
        let static_request = match static_request(&request) {
            Ok(request) => request,
            Err(error) => return serve_error_response(error),
        };
        let peer = StaticPeer(peer.unwrap_or_else(|| WebPeer {
            id: "static-anonymous".into(),
            signal: tokio_util::sync::CancellationToken::new(),
        }));
        let renderer = WebIndexRenderer {
            webserver: self.webserver.clone(),
        };
        let abort = RequestAbort {
            token: request.signal.clone(),
        };
        let outcome = self
            .fallback
            .serve(&static_request, &peer, &renderer, &abort)
            .await;
        match outcome {
            Ok(response) => dsh_host_webserver::units::u007c::WebResponse {
                status: response.status,
                status_text: None,
                headers: response.headers,
                body: response.body,
            },
            Err(error) => serve_error_response(error),
        }
    }
}

fn web_response(response: dsh_host_webserver::units::u007c::WebResponse) -> Response<Body> {
    let status = StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder().status(status);
    for (name, value) in response.headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::try_from(name.as_str()),
            HeaderValue::from_str(&value),
        ) {
            builder = builder.header(name, value);
        }
    }
    builder
        .body(Body::from(response.body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

use axum::response::IntoResponse;

/// Axum fallback seam. Transport-independent matching, method behavior,
/// traversal rejection, MIME, ETag, HEAD, and index rendering all happen in
/// the integrated webserver/static owners.
pub async fn handle(
    State(state): State<Arc<WebHostState>>,
    request: Request<Body>,
) -> Response<Body> {
    let Some(admission) = state.admission().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(assets) = state.assets().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (parts, body) = request.into_parts();
    let target = parts
        .uri
        .path_and_query()
        .map(|value| value.as_str().to_owned())
        .unwrap_or_else(|| parts.uri.path().to_owned());
    if !admission.is_trusted(&parts.method, &target, &parts.headers) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }

    let auth_requirement = match assets.authorization_for(&target) {
        Ok(requirement) => requirement,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let peer = match auth_requirement {
        AuthRequirement::Required => {
            match admission
                .authorize_index(&parts.method, &target, &parts.headers)
                .await
            {
                Ok(peer) => peer,
                Err(response) => return response,
            }
        }
        AuthRequirement::Anonymous => admission.browser_peer(),
    };
    let web_request = WebResourceRequest {
        method: parts.method.as_str().to_owned(),
        url: target,
        headers: super::admission::headers_vec(&parts.headers),
        body: Vec::new(),
        signal: None,
    };
    drop(body);
    match state.webserver().read_resource(web_request, peer.web).await {
        Ok(response) => web_response(response),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

// Keep this facade referenced in typechecking when no request signal exists.
#[allow(dead_code)]
fn never_aborted() -> NeverAbort {
    NeverAbort
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhost::admission::AdmissionController;
    use crate::webhost::{WebHostConfig, WebHostState, router};
    use axum::body::to_bytes;
    use axum::http::header;
    use dsh_host_authentication_token::units::u010c::{
        AuthenticationTokenRuntime, Config as AuthConfig, CredentialProviderFacade,
        InMemoryCredentialProvider, ProcessOwner,
    };
    use std::path::PathBuf;
    use tower::Service;

    struct Dist(PathBuf);

    impl Dist {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "dsh-webhost-assets-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join("index.html"), "<head></head><body>shell</body>").unwrap();
            std::fs::write(root.join("client-12345678_bg.wasm"), b"\0asm").unwrap();
            std::fs::write(root.join("app.js"), "export {}").unwrap();
            Self(root)
        }
    }

    impl Drop for Dist {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Fixture {
        router: Router,
        launch_target: String,
        _dist: Dist,
    }

    use axum::Router;

    async fn fixture() -> Fixture {
        let dist = Dist::new();
        let mut config = WebHostConfig::ephemeral();
        config.dist_index = Some(dist.0.join("index.html").to_string_lossy().into_owned());
        let credentials = InMemoryCredentialProvider::default();
        let runtime = AuthenticationTokenRuntime::create(
            &ProcessOwner::new(),
            &credentials as &dyn CredentialProviderFacade,
            AuthConfig::default(),
        )
        .await
        .unwrap();
        let launch = runtime.entry_url("http://127.0.0.1:3080").unwrap().url;
        let launch = Url::parse(&launch).unwrap();
        let launch_target = format!(
            "{}{}",
            launch.path(),
            launch
                .query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default()
        );
        let admission = AdmissionController::from_runtime(&config, runtime);
        let state = WebHostState::with_admission(config, None, Some(admission)).unwrap();
        Fixture {
            router: router(state),
            launch_target,
            _dist: dist,
        }
    }

    fn get(path: &str) -> Request<Body> {
        Request::builder()
            .uri(path)
            .header(header::HOST, "127.0.0.1:3080")
            .body(Body::empty())
            .unwrap()
    }

    fn cookie_pair(set_cookie: &str) -> &str {
        set_cookie.split(';').next().unwrap()
    }

    #[tokio::test]
    async fn launch_token_redirects_to_cookie_authenticated_index() {
        let Fixture {
            mut router,
            launch_target,
            _dist,
        } = fixture().await;

        let unauthenticated = router.call(get("/")).await.unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let exchange = router.call(get(&launch_target)).await.unwrap();
        assert_eq!(exchange.status(), StatusCode::SEE_OTHER);
        assert_eq!(exchange.headers()[header::LOCATION], "./");
        assert!(
            !exchange.headers()[header::LOCATION]
                .to_str()
                .unwrap()
                .contains("token=")
        );
        let set_cookie = exchange
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .next()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        let body = to_bytes(exchange.into_body(), 4096).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("token="));

        let mut authenticated = get("/");
        authenticated.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(cookie_pair(&set_cookie)).unwrap(),
        );
        let index = router.call(authenticated).await.unwrap();
        assert_eq!(index.status(), StatusCode::OK);
        assert_eq!(
            index.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(index.headers()[header::CACHE_CONTROL], "no-cache");
        assert!(index.headers().contains_key("content-security-policy"));
        assert_eq!(index.headers()["x-content-type-options"], "nosniff");
        let html = to_bytes(index.into_body(), 4096).await.unwrap();
        let html = String::from_utf8_lossy(&html);
        assert!(html.contains("<base href=\"./\">"));
        assert!(html.contains("id=\"dsh-boot-config\" type=\"application/json\""));
        assert!(html.contains("\"apiBase\":\"api\""));
        assert!(html.contains("\"assetBase\":\"./\""));
        assert!(!html.contains("unsafe-inline"));
    }

    #[tokio::test]
    async fn anonymous_assets_keep_static_security_and_method_semantics() {
        let Fixture {
            mut router, _dist, ..
        } = fixture().await;
        let wasm = router.call(get("/client-12345678_bg.wasm")).await.unwrap();
        assert_eq!(wasm.status(), StatusCode::OK);
        assert_eq!(wasm.headers()[header::CONTENT_TYPE], "application/wasm");
        assert_eq!(
            wasm.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert!(
            wasm.headers()[header::ETAG]
                .to_str()
                .unwrap()
                .starts_with("W/")
        );

        let traversal = router.call(get("/..%2f..%2foutside")).await.unwrap();
        assert_eq!(traversal.status(), StatusCode::FORBIDDEN);
        let missing = router.call(get("/missing.js")).await.unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let post = Request::builder()
            .method("POST")
            .uri("/app.js")
            .header(header::HOST, "127.0.0.1:3080")
            .body(Body::empty())
            .unwrap();
        let post = router.call(post).await.unwrap();
        assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(post.headers()[header::ALLOW], "GET, HEAD");
    }

    #[tokio::test]
    async fn cross_site_origin_is_denied_before_authentication() {
        let Fixture {
            mut router, _dist, ..
        } = fixture().await;
        let mut request = get("/");
        request.headers_mut().insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        let response = router.call(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let mut cross_site = get("/client-12345678_bg.wasm");
        cross_site
            .headers_mut()
            .insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        let response = router.call(cross_site).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}

// Install-asset validation and boot-config injection.
/// Install metadata file advertised by `index.html`.
pub const WEB_ASSET_MANIFEST_FILE: &str = "manifest.webmanifest";
/// Apple touch icon link advertised by `index.html`.
pub const APPLE_TOUCH_ICON_FILE: &str = "apple-touch-icon.png";
/// Light-mode fixed-color favicon.
pub const FAVICON_LIGHT_FILE: &str = "favicon.svg";
/// Dark-mode fixed-color favicon.
pub const FAVICON_DARK_FILE: &str = "favicon-dark.svg";
/// Per-file byte budget for install metadata/images consumed during host startup.
/// The product icons are small PNG/SVG assets; this cap prevents a corrupt dist
/// tree from turning validation into uncontrolled memory growth.
pub const MAX_WEB_INSTALL_ASSET_BYTES: u64 = 8 * 1024 * 1024;
/// Bounded manifest icon table. The oracle declares three icons; the headroom
/// allows product evolution without making host memory proportional to hostile input.
pub const MAX_WEB_MANIFEST_ICONS: usize = 16;

/// Failure while validating or consuming web install assets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAssetError(pub String);

impl WebAssetError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl Display for WebAssetError {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

impl Error for WebAssetError {}

impl From<BootConfigError> for WebAssetError {
    fn from(error: BootConfigError) -> Self {
        Self(error.to_string())
    }
}

/// PNG purpose declared by the oracle manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebIconPurpose {
    Any,
    Maskable,
}

/// One icon declaration in `manifest.webmanifest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebManifestIcon {
    pub src: String,
    pub sizes: String,
    #[serde(rename = "type")]
    pub media_type: String,
    pub purpose: WebIconPurpose,
}

/// Browser install manifest. Unknown members are rejected at this product wire
/// boundary; in particular an explicit `id` is intentionally absent because it
/// would collapse distinct public mounts into one installed application identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebAssetManifest {
    pub name: String,
    pub short_name: String,
    pub start_url: String,
    pub scope: String,
    pub display: String,
    pub background_color: String,
    pub theme_color: String,
    pub icons: Vec<WebManifestIcon>,
}

fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

/// Width/height pairs declared by one sizes member, in declaration order.
pub fn parse_icon_sizes(sizes: &str) -> Result<Vec<(u32, u32)>, WebAssetError> {
    let parsed = sizes
        .split_whitespace()
        .map(parse_size)
        .collect::<Option<Vec<_>>>()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| {
            WebAssetError::new(format!(
                "web assets: manifest icon sizes {sizes:?} must be widthxheight values"
            ))
        })?;
    if parsed
        .iter()
        .any(|(width, height)| *width == 0 || *height == 0)
    {
        return Err(WebAssetError::new(
            "web assets: manifest icon dimensions must be positive",
        ));
    }
    Ok(parsed)
}

fn valid_hex_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

fn valid_icon_reference(src: &str) -> bool {
    !src.is_empty()
        && !src.starts_with('/')
        && !src.contains('\\')
        && !src.contains('?')
        && !src.contains('#')
        && src
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

impl WebAssetManifest {
    /// Validate the install-manifest contract independently of filesystem state.
    pub fn validate(&self) -> Result<(), WebAssetError> {
        if self.name.trim().is_empty() || self.short_name.trim().is_empty() {
            return Err(WebAssetError::new(
                "web assets: manifest name and short_name must be non-empty",
            ));
        }
        if self.start_url != "./" || self.scope != "./" {
            return Err(WebAssetError::new(
                "web assets: manifest start_url and scope must be mount-relative \"./\"",
            ));
        }
        if self.display != "standalone" {
            return Err(WebAssetError::new(
                "web assets: manifest display must be \"standalone\"",
            ));
        }
        if !valid_hex_color(&self.background_color) || !valid_hex_color(&self.theme_color) {
            return Err(WebAssetError::new(
                "web assets: manifest colors must be #rrggbb values",
            ));
        }
        if self.icons.is_empty() || self.icons.len() > MAX_WEB_MANIFEST_ICONS {
            return Err(WebAssetError::new(format!(
                "web assets: manifest must declare 1 through {MAX_WEB_MANIFEST_ICONS} icons"
            )));
        }
        for icon in &self.icons {
            if !valid_icon_reference(&icon.src) {
                return Err(WebAssetError::new(format!(
                    "web assets: manifest icon source {:?} is not a safe relative reference",
                    icon.src
                )));
            }
            if icon.media_type != "image/png" {
                return Err(WebAssetError::new(format!(
                    "web assets: manifest icon {:?} must be image/png",
                    icon.src
                )));
            }
            let sizes = parse_icon_sizes(&icon.sizes)?;
            if sizes.iter().any(|(width, height)| width != height) {
                return Err(WebAssetError::new(format!(
                    "web assets: manifest icon {:?} must declare square dimensions",
                    icon.src
                )));
            }
        }
        Ok(())
    }

    /// All manifest-declared icon references in declaration order.
    pub fn icon_references(&self) -> Vec<&str> {
        self.icons.iter().map(|icon| icon.src.as_str()).collect()
    }
}

/// Parse and validate manifest JSON.
pub fn parse_web_asset_manifest(text: &str) -> Result<WebAssetManifest, WebAssetError> {
    let manifest: WebAssetManifest = serde_json::from_str(text).map_err(|error| {
        WebAssetError::new(format!(
            "web assets: cannot parse {WEB_ASSET_MANIFEST_FILE}: {error}"
        ))
    })?;
    manifest.validate()?;
    Ok(manifest)
}

/// Exact product manifest pinned by the TypeScript install-metadata oracle.
pub fn oracle_web_asset_manifest() -> WebAssetManifest {
    WebAssetManifest {
        name: "DeepSeek Harness".into(),
        short_name: "DSH".into(),
        start_url: "./".into(),
        scope: "./".into(),
        display: "standalone".into(),
        background_color: "#ffffff".into(),
        theme_color: "#ffffff".into(),
        icons: vec![
            WebManifestIcon {
                src: "icon-192.png".into(),
                sizes: "192x192".into(),
                media_type: "image/png".into(),
                purpose: WebIconPurpose::Any,
            },
            WebManifestIcon {
                src: "icon-512.png".into(),
                sizes: "512x512".into(),
                media_type: "image/png".into(),
                purpose: WebIconPurpose::Any,
            },
            WebManifestIcon {
                src: "icon-maskable-512.png".into(),
                sizes: "512x512".into(),
                media_type: "image/png".into(),
                purpose: WebIconPurpose::Maskable,
            },
        ],
    }
}

/// One manifest icon whose referenced file was consumed and checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsumedManifestIcon {
    pub declaration: WebManifestIcon,
    pub file: PathBuf,
    pub width: u32,
    pub height: u32,
    pub byte_len: usize,
}

/// Complete validated install-asset set consumed by the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAssets {
    pub manifest: WebAssetManifest,
    pub icons: Vec<ConsumedManifestIcon>,
    pub apple_touch_icon: PathBuf,
    pub favicon_light: PathBuf,
    pub favicon_dark: PathBuf,
}

impl WebAssets {
    /// Every dist-relative install asset the host must make available, including
    /// the manifest itself and the two link-only icons outside the manifest.
    pub fn required_dist_files(&self) -> BTreeSet<String> {
        let mut files = BTreeSet::from([
            WEB_ASSET_MANIFEST_FILE.to_owned(),
            APPLE_TOUCH_ICON_FILE.to_owned(),
            FAVICON_LIGHT_FILE.to_owned(),
            FAVICON_DARK_FILE.to_owned(),
        ]);
        files.extend(
            self.manifest
                .icon_references()
                .into_iter()
                .map(str::to_owned),
        );
        files
    }
}

fn png_dimensions(file: &Path, bytes: &[u8]) -> Result<(u32, u32), WebAssetError> {
    let image =
        image::load_from_memory_with_format(bytes, image::ImageFormat::Png).map_err(|error| {
            WebAssetError::new(format!(
                "web assets: cannot decode PNG {}: {error}",
                file.display()
            ))
        })?;
    Ok((image.width(), image.height()))
}

async fn read_required(root: &Path, reference: &str) -> Result<(PathBuf, Vec<u8>), WebAssetError> {
    let file = root.join(reference);
    let metadata = dsh_prelude::tokio::fs::metadata(&file)
        .await
        .map_err(|error| {
            WebAssetError::new(format!(
                "web assets: cannot inspect {}: {error}",
                file.display()
            ))
        })?;
    if metadata.len() > MAX_WEB_INSTALL_ASSET_BYTES {
        return Err(WebAssetError::new(format!(
            "web assets: {} is {} bytes, above the {} byte install-asset budget",
            file.display(),
            metadata.len(),
            MAX_WEB_INSTALL_ASSET_BYTES
        )));
    }
    let bytes = dsh_prelude::tokio::fs::read(&file).await.map_err(|error| {
        WebAssetError::new(format!(
            "web assets: cannot read {}: {error}",
            file.display()
        ))
    })?;
    Ok((file, bytes))
}

/// Load and consume the install manifest from one dist root. Every manifest
/// icon must exist as a decodable PNG whose pixel dimensions match its declared
/// square size; the link-only Apple icon must be the oracle's 180×180 PNG.
pub async fn load_web_assets(dist_root: impl AsRef<Path>) -> Result<WebAssets, WebAssetError> {
    let root = dist_root.as_ref();
    let (_, manifest_bytes) = read_required(root, WEB_ASSET_MANIFEST_FILE).await?;
    let manifest_text = String::from_utf8(manifest_bytes).map_err(|error| {
        WebAssetError::new(format!(
            "web assets: {WEB_ASSET_MANIFEST_FILE} is not UTF-8: {error}"
        ))
    })?;
    let manifest = parse_web_asset_manifest(&manifest_text)?;

    let mut icons = Vec::with_capacity(manifest.icons.len());
    for declaration in manifest.icons.clone() {
        let (file, bytes) = read_required(root, &declaration.src).await?;
        let (width, height) = png_dimensions(&file, &bytes)?;
        let declared = parse_icon_sizes(&declaration.sizes)?;
        if !declared.contains(&(width, height)) {
            return Err(WebAssetError::new(format!(
                "web assets: {} decodes as {width}x{height}, outside declared sizes {:?}",
                file.display(),
                declaration.sizes
            )));
        }
        icons.push(ConsumedManifestIcon {
            declaration,
            file,
            width,
            height,
            byte_len: bytes.len(),
        });
    }

    let (apple_touch_icon, apple_bytes) = read_required(root, APPLE_TOUCH_ICON_FILE).await?;
    if png_dimensions(&apple_touch_icon, &apple_bytes)? != (180, 180) {
        return Err(WebAssetError::new(format!(
            "web assets: {APPLE_TOUCH_ICON_FILE} must decode as 180x180"
        )));
    }
    let (favicon_light, light_bytes) = read_required(root, FAVICON_LIGHT_FILE).await?;
    let (favicon_dark, dark_bytes) = read_required(root, FAVICON_DARK_FILE).await?;
    validate_fixed_favicons(
        &String::from_utf8(light_bytes).map_err(|error| {
            WebAssetError::new(format!(
                "web assets: {FAVICON_LIGHT_FILE} is not UTF-8: {error}"
            ))
        })?,
        &String::from_utf8(dark_bytes).map_err(|error| {
            WebAssetError::new(format!(
                "web assets: {FAVICON_DARK_FILE} is not UTF-8: {error}"
            ))
        })?,
    )?;

    Ok(WebAssets {
        manifest,
        icons,
        apple_touch_icon,
        favicon_light,
        favicon_dark,
    })
}

/// Validate the oracle's fixed-color favicon pair: neither carries a runtime
/// stylesheet, and the dark SVG is exactly the light SVG with white ink.
pub fn validate_fixed_favicons(light: &str, dark: &str) -> Result<(), WebAssetError> {
    if light.contains("<style>") || dark.contains("<style>") {
        return Err(WebAssetError::new(
            "web assets: favicons must be fixed-color SVG without a style element",
        ));
    }
    if !light.contains("fill=\"#000\"") || !dark.contains("fill=\"#fff\"") {
        return Err(WebAssetError::new(
            "web assets: favicons must use #000 light ink and #fff dark ink",
        ));
    }
    if dark.replace("fill=\"#fff\"", "fill=\"#000\"") != light {
        return Err(WebAssetError::new(
            "web assets: dark favicon must be the light favicon with inverted fixed ink",
        ));
    }
    Ok(())
}

fn contains_link_with_href(html: &str, needle_before_href: &str, file: &str) -> bool {
    for prefix in ["./", "/"] {
        let needle = format!("{needle_before_href}=\"{prefix}{file}\"");
        if html.contains(&needle) {
            return true;
        }
    }
    false
}

/// Validate the install-asset links and metadata required by the source/built
/// index oracle. Both the source root-absolute form (`/file`) and built
/// document-relative form (`./file`) are accepted because Vite rewrites the
/// latter from the former under `base: './'`.
pub fn validate_index_asset_links(html: &str) -> Result<(), WebAssetError> {
    let required_literals = [
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\" />",
        "<meta name=\"mobile-web-app-capable\" content=\"yes\" />",
        "<meta name=\"apple-mobile-web-app-title\" content=\"DSH\" />",
    ];
    for literal in required_literals {
        if !html.contains(literal) {
            return Err(WebAssetError::new(format!(
                "web assets: index is missing required metadata {literal}"
            )));
        }
    }
    if !contains_link_with_href(html, "<link rel=\"manifest\" href", WEB_ASSET_MANIFEST_FILE) {
        return Err(WebAssetError::new(
            "web assets: index is missing the web manifest link",
        ));
    }
    if !contains_link_with_href(
        html,
        "<link rel=\"apple-touch-icon\" href",
        APPLE_TOUCH_ICON_FILE,
    ) {
        return Err(WebAssetError::new(
            "web assets: index is missing the Apple touch icon link",
        ));
    }
    let dark = format!(
        "<link rel=\"icon\" type=\"image/svg+xml\" href=\"./{FAVICON_DARK_FILE}\" media=\"(prefers-color-scheme: dark)\" />"
    );
    let dark_source = dark.replace("\"./", "\"/");
    let light = format!(
        "<link rel=\"icon\" type=\"image/svg+xml\" href=\"./{FAVICON_LIGHT_FILE}\" media=\"(prefers-color-scheme: light)\" />"
    );
    let light_source = light.replace("\"./", "\"/");
    if ![dark.clone(), dark_source]
        .iter()
        .any(|needle| html.contains(needle))
        || ![light.clone(), light_source]
            .iter()
            .any(|needle| html.contains(needle))
    {
        return Err(WebAssetError::new(
            "web assets: index is missing fixed-color favicon media links",
        ));
    }
    Ok(())
}

fn validate_host_origin(host_origin: &str) -> Result<String, BootConfigError> {
    let url = Url::parse(host_origin).map_err(|error| {
        BootConfigError(format!(
            "web boot: stream host origin must be an absolute HTTP(S) origin: {error}"
        ))
    })?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !matches!(url.path(), "" | "/")
    {
        return Err(BootConfigError(
            "web boot: stream host origin must be only an HTTP(S) scheme, host, and optional port"
                .into(),
        ));
    }
    Ok(host_origin.trim_end_matches('/').to_owned())
}

fn host_origin_boot_config(host_origin: &str) -> Result<BootConfig, BootConfigError> {
    let origin = validate_host_origin(host_origin)?;
    served_boot_config(Some(origin))
}

fn served_boot_config(stream_base_url: Option<String>) -> Result<BootConfig, BootConfigError> {
    let config = BootConfig {
        api_base: Some(DEFAULT_API_BASE.into()),
        stream_base_url,
        web_socket_base: None,
        asset_base: Some(DEFAULT_ASSET_BASE.into()),
        asset_manifest: None,
        initial_route: None,
    };
    config.validate()?;
    Ok(config)
}

/// Build the validated config a host injects for one page. `host_origin` is
/// exactly the oracle's `streamBaseUrl` input; API and asset references remain
/// document-relative so public mounts keep their mount path. Workspace/session
/// deep-link data in `page_location` is copied into the authenticated boot
/// payload, where the client consumes it once.
pub fn host_boot_config(
    host_origin: &str,
    page_location: &str,
) -> Result<BootConfig, BootConfigError> {
    let mut config = host_origin_boot_config(host_origin)?;
    config.initial_route = parse_initial_route_location(page_location)?;
    config.validate()?;
    Ok(config)
}

/// Convert a validated boot config into the host webserver's structured HTML
/// injection row. The row is a non-executable JSON data element rather than a
/// `global` row because the product CSP never executes inline JavaScript. The
/// caller inserts this row before any script rows that read the config;
/// [`prepend_boot_config_injection`] expresses that ordering.
pub fn boot_config_injection(config: &BootConfig) -> Result<IndexInjection, BootConfigError> {
    Ok(IndexInjection::Html {
        placement: IndexInjectionPlacement::Head,
        html: render_boot_config_element(config)?,
    })
}

/// Insert the boot-config data element at the head of an injection table. Strict
/// row ordering is part of the oracle contract, so this helper deliberately
/// returns an error rather than silently appending config after scripts that need it.
pub fn prepend_boot_config_injection(
    rows: &mut Vec<IndexInjection>,
    config: &BootConfig,
) -> Result<(), BootConfigError> {
    rows.insert(0, boot_config_injection(config)?);
    Ok(())
}

/// Hook shape accepted by the native web server's structured-index injector.
pub type BootConfigInjectionHook =
    Arc<dyn Fn(&mut Vec<IndexInjection>, &WebPeer) + Send + Sync + 'static>;

/// Build a validated structured-index injection hook for one public host
/// origin. The hook prepends the config ahead of any module-system scripts
/// contributed by later listeners. Per-page workspace/session deep links are
/// intentionally not captured here: `BrowserApp::with_location` consumes the
/// browser's actual location unless a host adapter deliberately injects an
/// explicit route with [`host_boot_config`].
pub fn boot_config_injection_hook(
    host_origin: &str,
) -> Result<BootConfigInjectionHook, BootConfigError> {
    let injection = boot_config_injection(&host_origin_boot_config(host_origin)?)?;
    Ok(Arc::new(move |rows, _peer| {
        rows.insert(0, injection.clone());
    }))
}

/// Register boot-config injection on the existing native web-server composition
/// seam. The returned registration guard follows the server's normal effect
/// ownership: dropping it removes this contribution.
pub fn register_boot_config_injection(
    server: &WebServer,
    host_origin: &str,
) -> Result<RegistrationGuard, BootConfigError> {
    Ok(server.on_index_inject(boot_config_injection_hook(host_origin)?))
}

/// Build the production injection hook used by the integrated host. The hook
/// derives the actual listened origin at render time, so an ephemeral port 0
/// configuration never publishes a dead stream base. Before listen, or in an
/// embedded caller that renders without a socket, the stream base is omitted
/// and the client resolves the document mount instead.
pub fn dynamic_boot_config_injection_hook(server: &Arc<WebServer>) -> BootConfigInjectionHook {
    let server = Arc::downgrade(server);
    Arc::new(move |rows, _peer| {
        let Some(server) = server.upgrade() else {
            return;
        };
        let config = served_boot_config(server.origin().ok())
            .expect("webserver origins and fixed document-relative bases are validated");
        rows.insert(
            0,
            boot_config_injection(&config)
                .expect("validated served boot config always renders as JSON data"),
        );
    })
}

/// Register production boot-config injection and return its effect guard.
pub fn register_dynamic_boot_config_injection(server: &Arc<WebServer>) -> RegistrationGuard {
    server.on_index_inject(dynamic_boot_config_injection_hook(server))
}

#[cfg(test)]
mod boot_asset_tests {
    use super::*;
    use image::ImageEncoder;
    use serde_json::json;

    const INDEX: &str = r#"<!doctype html><html><head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<link rel="manifest" href="/manifest.webmanifest" />
<link rel="apple-touch-icon" href="/apple-touch-icon.png" />
<meta name="mobile-web-app-capable" content="yes" />
<meta name="apple-mobile-web-app-title" content="DSH" />
<link rel="icon" type="image/svg+xml" href="/favicon-dark.svg" media="(prefers-color-scheme: dark)" />
<link rel="icon" type="image/svg+xml" href="/favicon.svg" media="(prefers-color-scheme: light)" />
<title>DSH Local Build</title></head><body></body></html>"#;

    #[test]
    fn oracle_manifest_shape_is_valid_and_has_no_id() {
        let manifest = oracle_web_asset_manifest();
        manifest.validate().unwrap();
        let value = serde_json::to_value(&manifest).unwrap();
        assert_eq!(value["name"], json!("DeepSeek Harness"));
        assert!(value.get("id").is_none());
        assert_eq!(
            manifest.icon_references(),
            ["icon-192.png", "icon-512.png", "icon-maskable-512.png"]
        );
    }

    #[test]
    fn manifest_validation_rejects_mount_identity_and_bad_icons() {
        let mut manifest = oracle_web_asset_manifest();
        manifest.start_url = "/".into();
        assert!(manifest.validate().is_err());
        let mut manifest = oracle_web_asset_manifest();
        manifest.icons[0].sizes = "192x193".into();
        assert!(manifest.validate().is_err());
        let mut manifest = oracle_web_asset_manifest();
        manifest.icons[0].src = "../icon.png".into();
        assert!(manifest.validate().is_err());
        let mut manifest = oracle_web_asset_manifest();
        manifest
            .icons
            .resize(MAX_WEB_MANIFEST_ICONS + 1, manifest.icons[0].clone());
        assert!(manifest.validate().is_err());
        assert!(parse_web_asset_manifest(r#"{"id":"x"}"#).is_err());
    }

    fn write_test_png(path: &Path, size: u32) {
        let pixels = vec![255u8; size as usize * size as usize * 4];
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&pixels, size, size, image::ExtendedColorType::Rgba8)
            .unwrap();
        std::fs::write(path, png).unwrap();
    }

    fn asset_test_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "dsh-web-assets-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_asset_fixture(root: &Path) {
        std::fs::write(
            root.join(WEB_ASSET_MANIFEST_FILE),
            serde_json::to_string_pretty(&oracle_web_asset_manifest()).unwrap(),
        )
        .unwrap();
        for icon in oracle_web_asset_manifest().icons {
            let (size, _) = parse_icon_sizes(&icon.sizes).unwrap()[0];
            write_test_png(&root.join(icon.src), size);
        }
        write_test_png(&root.join(APPLE_TOUCH_ICON_FILE), 180);
        std::fs::write(
            root.join(FAVICON_LIGHT_FILE),
            r##"<svg><path fill="#000" d="M0 0"/></svg>"##,
        )
        .unwrap();
        std::fs::write(
            root.join(FAVICON_DARK_FILE),
            r##"<svg><path fill="#fff" d="M0 0"/></svg>"##,
        )
        .unwrap();
    }

    #[test]
    fn load_web_assets_consumes_manifest_files_and_dimensions() {
        let root = asset_test_root("complete");
        write_asset_fixture(&root);
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let assets = runtime.block_on(load_web_assets(&root)).unwrap();
        assert_eq!(assets.icons.len(), 3);
        assert_eq!(assets.icons[0].width, 192);
        assert!(
            assets
                .required_dist_files()
                .contains(WEB_ASSET_MANIFEST_FILE)
        );
        assert!(
            assets
                .required_dist_files()
                .contains("icon-maskable-512.png")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn load_web_assets_rejects_dimension_mismatch() {
        let root = asset_test_root("mismatch");
        write_asset_fixture(&root);
        write_test_png(&root.join("icon-192.png"), 32);
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert!(runtime.block_on(load_web_assets(&root)).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn load_web_assets_enforces_the_install_asset_byte_budget() {
        let root = asset_test_root("oversized");
        write_asset_fixture(&root);
        let oversized = std::fs::File::create(root.join(APPLE_TOUCH_ICON_FILE)).unwrap();
        oversized.set_len(MAX_WEB_INSTALL_ASSET_BYTES + 1).unwrap();
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let error = runtime.block_on(load_web_assets(&root)).unwrap_err();
        assert!(error.to_string().contains("install-asset budget"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fixed_favicon_pair_validation_matches_the_oracle() {
        let light = r##"<svg><path fill="#000" d="M0 0"/></svg>"##;
        let dark = r##"<svg><path fill="#fff" d="M0 0"/></svg>"##;
        validate_fixed_favicons(light, dark).unwrap();
        assert!(validate_fixed_favicons(light, light).is_err());
        assert!(
            validate_fixed_favicons(&light.replace("fill", "<style>x</style>fill"), dark).is_err()
        );
    }

    #[test]
    fn index_validation_accepts_source_links_and_rejects_missing_manifest() {
        validate_index_asset_links(INDEX).unwrap();
        validate_index_asset_links(&INDEX.replace("\"/", "\"./")).unwrap();
        assert!(
            validate_index_asset_links(&INDEX.replace(
                "<link rel=\"manifest\" href=\"/manifest.webmanifest\" />",
                ""
            ))
            .is_err()
        );
    }

    #[test]
    fn host_config_carries_document_relative_bases_and_deep_link_route() {
        let config = host_boot_config(
            "https://host.test:3080/",
            "https://host.test:3080/app/?workspace=w&session=s",
        )
        .unwrap();
        assert_eq!(config.api_base.as_deref(), Some("api"));
        assert_eq!(
            config.stream_base_url.as_deref(),
            Some("https://host.test:3080")
        );
        assert_eq!(config.asset_base.as_deref(), Some("./"));
        assert_eq!(
            config.initial_route,
            Some(dsh_client_web::webclient::InitialRoute::Session {
                workspace_id: Some("w".into()),
                session_id: "s".into(),
            })
        );
        assert!(host_boot_config("https://host.test/mount", "https://host.test/").is_err());
    }

    #[test]
    fn injection_is_a_json_data_element_and_prepends_before_scripts() {
        let config = host_boot_config("http://127.0.0.1:3080", "http://127.0.0.1:3080/").unwrap();
        let row = boot_config_injection(&config).unwrap();
        let IndexInjection::Html {
            placement,
            ref html,
        } = row
        else {
            panic!("boot config must inject a non-executable HTML data element");
        };
        assert_eq!(placement, IndexInjectionPlacement::Head);
        assert!(html.contains("id=\"dsh-boot-config\" type=\"application/json\""));
        assert!(html.contains("\"streamBaseUrl\":\"http://127.0.0.1:3080\""));
        assert!(!html.contains("globalThis"));
        let mut rows = vec![IndexInjection::ScriptPreload {
            src: "boot.js".into(),
        }];
        prepend_boot_config_injection(&mut rows, &config).unwrap();
        assert!(matches!(rows[0], IndexInjection::Html { .. }));
        assert!(matches!(rows[1], IndexInjection::ScriptPreload { .. }));
    }
}
