//! Host-injected boot configuration and URL resolution for the browser client.
//!
//! The wire value lives beside `window.__DSH_BOOT__` as
//! `window.__DSH_BOOT_CONFIG__`. It is intentionally small and JSON-only: the
//! host declares how the page reaches unary API calls, the Gateway WebSocket,
//! and package/static assets, plus any workspace/session route selected by the
//! first URL. This module validates that wire boundary before the application
//! state consumes it.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};

use percent_encoding::percent_decode_str;
use serde::de::{self, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use url::Url;

/// Page global carrying [`BootConfig`].
pub const BOOT_CONFIG_GLOBAL: &str = "__DSH_BOOT_CONFIG__";
/// HTML data element carrying [`BootConfig`] without executable inline script.
pub const BOOT_CONFIG_ELEMENT_ID: &str = "dsh-boot-config";
/// Serialized boot-config byte budget. Boot data is a small routing/artifact
/// contract; bounding it prevents a corrupt document or host row from making
/// client startup memory proportional to attacker-controlled markup.
pub const MAX_BOOT_CONFIG_BYTES: usize = 16 * 1024;
/// Bounded number of stylesheet artifacts in one generated asset manifest.
pub const MAX_ASSET_MANIFEST_CSS: usize = 16;
/// Bounded byte length of one generated asset reference.
pub const MAX_ASSET_REFERENCE_BYTES: usize = 512;
/// Document-relative unary API base used by the served application.
pub const DEFAULT_API_BASE: &str = "api";
/// Asset references already include their `plugins/...` route, so their default
/// base is the document base itself.
pub const DEFAULT_ASSET_BASE: &str = "./";
/// Gateway Mux path resolved through the WebSocket base.
pub const GATEWAY_MUX_PATH: &str = "/api/remote.mux";

/// Validation or resolution failure at the boot-config boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootConfigError(pub String);

impl BootConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl Display for BootConfigError {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

impl Error for BootConfigError {}

/// Initial application route selected by the host or by a workspace/session
/// deep link. Session ids are globally unique; the workspace member is retained
/// as navigation context when the link supplied it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitialRoute {
    /// No entity route; ordinary startup restoration decides the first view.
    Home,
    /// Open one workspace's current/blank session.
    Workspace { workspace_id: String },
    /// Open one session, optionally inside a known workspace.
    Session {
        workspace_id: Option<String>,
        session_id: String,
    },
}

impl InitialRoute {
    /// Validate identifiers shared by every route form.
    pub fn validate(&self) -> Result<(), BootConfigError> {
        match self {
            Self::Home => Ok(()),
            Self::Workspace { workspace_id } => validate_route_id("workspaceId", workspace_id),
            Self::Session {
                workspace_id,
                session_id,
            } => {
                validate_route_id("sessionId", session_id)?;
                if let Some(workspace_id) = workspace_id {
                    validate_route_id("workspaceId", workspace_id)?;
                }
                Ok(())
            }
        }
    }

    pub fn workspace_id(&self) -> Option<&str> {
        match self {
            Self::Home => None,
            Self::Workspace { workspace_id } => Some(workspace_id),
            Self::Session { workspace_id, .. } => workspace_id.as_deref(),
        }
    }

    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::Session { session_id, .. } => Some(session_id),
            Self::Home | Self::Workspace { .. } => None,
        }
    }
}

fn validate_route_id(field: &str, value: &str) -> Result<(), BootConfigError> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(BootConfigError::new(format!(
            "web boot: initial route {field} must be a non-empty identifier"
        )));
    }
    Ok(())
}

impl Serialize for InitialRoute {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(None)?;
        match self {
            Self::Home => {
                map.serialize_entry("kind", "home")?;
            }
            Self::Workspace { workspace_id } => {
                map.serialize_entry("kind", "workspace")?;
                map.serialize_entry("workspaceId", workspace_id)?;
            }
            Self::Session {
                workspace_id,
                session_id,
            } => {
                map.serialize_entry("kind", "session")?;
                if let Some(workspace_id) = workspace_id {
                    map.serialize_entry("workspaceId", workspace_id)?;
                }
                map.serialize_entry("sessionId", session_id)?;
            }
        }
        map.end()
    }
}

struct InitialRouteVisitor;

impl<'de> Visitor<'de> for InitialRouteVisitor {
    type Value = InitialRoute;

    fn expecting(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an initial route object")
    }

    fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut kind: Option<String> = None;
        let mut workspace_id: Option<String> = None;
        let mut session_id: Option<String> = None;
        while let Some(key) = access.next_key::<String>()? {
            match key.as_str() {
                "kind" => {
                    if kind.is_some() {
                        return Err(de::Error::duplicate_field("kind"));
                    }
                    kind = Some(access.next_value()?);
                }
                "workspaceId" | "workspace" => {
                    if workspace_id.is_some() {
                        return Err(de::Error::duplicate_field("workspaceId"));
                    }
                    workspace_id = Some(access.next_value()?);
                }
                "sessionId" | "session" => {
                    if session_id.is_some() {
                        return Err(de::Error::duplicate_field("sessionId"));
                    }
                    session_id = Some(access.next_value()?);
                }
                _ => {
                    let _ignored: de::IgnoredAny = access.next_value()?;
                }
            }
        }
        let kind_text = kind.as_deref().unwrap_or(if session_id.is_some() {
            "session"
        } else if workspace_id.is_some() {
            "workspace"
        } else {
            "home"
        });
        let route = match kind_text {
            "home" => {
                if workspace_id.is_some() || session_id.is_some() {
                    return Err(de::Error::custom(
                        "home initial route cannot carry workspaceId or sessionId",
                    ));
                }
                InitialRoute::Home
            }
            "workspace" => {
                if session_id.is_some() {
                    return Err(de::Error::custom(
                        "workspace initial route cannot carry sessionId",
                    ));
                }
                InitialRoute::Workspace {
                    workspace_id: workspace_id
                        .ok_or_else(|| de::Error::missing_field("workspaceId"))?,
                }
            }
            "session" => InitialRoute::Session {
                workspace_id,
                session_id: session_id.ok_or_else(|| de::Error::missing_field("sessionId"))?,
            },
            other => {
                return Err(de::Error::custom(format!(
                    "unknown initial route kind {other:?}"
                )));
            }
        };
        route.validate().map_err(de::Error::custom)?;
        Ok(route)
    }
}

impl<'de> Deserialize<'de> for InitialRoute {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_map(InitialRouteVisitor)
    }
}

/// Generated immutable browser-artifact references. The names are data, not
/// executable input: the generated HTML selects them at build time, while the
/// manifest lets host/client validation detect a mismatched artifact set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AssetManifest {
    /// Generated wasm-bindgen JavaScript glue module.
    pub glue_js: String,
    /// Compiled Rust WASM artifact referenced by the glue module.
    pub wasm: String,
    /// External stylesheet artifacts required before the application shell mounts.
    pub css: Vec<String>,
}

impl AssetManifest {
    /// Validate artifact references at the host/document boundary.
    pub fn validate(&self) -> Result<(), BootConfigError> {
        validate_generated_asset("assetManifest.glue_js", &self.glue_js, ".js")?;
        validate_generated_asset("assetManifest.wasm", &self.wasm, ".wasm")?;
        if self.css.is_empty() || self.css.len() > MAX_ASSET_MANIFEST_CSS {
            return Err(BootConfigError::new(format!(
                "web boot: assetManifest.css must contain 1 through {MAX_ASSET_MANIFEST_CSS} stylesheets"
            )));
        }
        for css in &self.css {
            validate_generated_asset("assetManifest.css", css, ".css")?;
        }
        Ok(())
    }
}

fn validate_generated_asset(
    field: &str,
    value: &str,
    extension: &str,
) -> Result<(), BootConfigError> {
    if value.len() > MAX_ASSET_REFERENCE_BYTES
        || !valid_asset_reference(value)
        || !value.ends_with(extension)
    {
        return Err(BootConfigError::new(format!(
            "web boot: {field} must be a bounded safe relative {extension} reference"
        )));
    }
    Ok(())
}

/// JSON boot configuration injected by the host.
///
/// All base fields are optional for compatibility with a directly served
/// document: omission selects the oracle's document-relative behavior. Once a
/// field is present it must be a non-empty HTTP(S) URL or document-relative
/// reference; `webSocketBase` additionally accepts WS(S).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct BootConfig {
    /// Unary API base. The browser oracle's default is document-relative `api`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_base: Option<String>,
    /// HTTP(S) Host base used to derive the WebSocket carrier, exactly like
    /// `__DSH_TRANSPORT__.streamBaseUrl` in the browser/desktop oracle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_base_url: Option<String>,
    /// Explicit WebSocket base. When present it wins over the base derived from
    /// `streamBaseUrl`; this is the native carrier seam, not a browser-global field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_socket_base: Option<String>,
    /// Base against which complete package-asset references resolve. References
    /// already contain `plugins/<package>/assets/...`; the default is `./`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_base: Option<String>,
    /// Generated immutable artifact manifest. It is optional because native
    /// shells and tests consume routing/transport configuration without a WASM
    /// artifact set; the browser dist always declares it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_manifest: Option<AssetManifest>,
    /// Workspace/session route selected before ordinary startup restoration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_route: Option<InitialRoute>,
}

impl BootConfig {
    /// Validate every configured value before it is injected or consumed.
    pub fn validate(&self) -> Result<(), BootConfigError> {
        if let Some(value) = &self.api_base {
            validate_base_text("apiBase", value, &["http", "https"])?;
        }
        if let Some(value) = &self.stream_base_url {
            validate_base_text("streamBaseUrl", value, &["http", "https"])?;
        }
        if let Some(value) = &self.web_socket_base {
            validate_base_text("webSocketBase", value, &["http", "https", "ws", "wss"])?;
        }
        if let Some(value) = &self.asset_base {
            validate_base_text("assetBase", value, &["http", "https"])?;
        }
        if let Some(manifest) = &self.asset_manifest {
            manifest.validate()?;
        }
        if let Some(route) = &self.initial_route {
            route.validate()?;
        }
        Ok(())
    }
}

/// Parse the raw page global. Shape and field-type failures are loud because a
/// page with a partial boot configuration would otherwise connect to a different
/// host or asset generation than the one that served it.
pub fn parse_boot_config(wire: &Value) -> Result<BootConfig, BootConfigError> {
    if !wire.is_object() {
        return Err(BootConfigError::new(
            "web boot: boot config must be an object",
        ));
    }
    let config: BootConfig = serde_json::from_value(wire.clone())
        .map_err(|error| BootConfigError::new(format!("web boot: invalid boot config: {error}")))?;
    config.validate()?;
    Ok(config)
}

/// Parse the serialized content of the boot-config data element. Unlike the
/// document's total HTML, this input is explicitly byte-bounded before JSON
/// materialization.
pub fn parse_boot_config_text(text: &str) -> Result<BootConfig, BootConfigError> {
    if text.len() > MAX_BOOT_CONFIG_BYTES {
        return Err(BootConfigError::new(format!(
            "web boot: boot config exceeds the {MAX_BOOT_CONFIG_BYTES}-byte budget"
        )));
    }
    if text.trim().is_empty() {
        return Err(BootConfigError::new(
            "web boot: boot config data element is empty",
        ));
    }
    let wire: Value = serde_json::from_str(text).map_err(|error| {
        BootConfigError::new(format!("web boot: invalid boot config JSON: {error}"))
    })?;
    parse_boot_config(&wire)
}

/// Serialize a validated boot config for embedding in a JSON data element.
/// `<` is escaped so host-controlled values cannot terminate the raw-text
/// script element; the result remains exactly valid JSON after XML/HTML text
/// extraction because JSON string escapes are part of the serialized value.
pub fn boot_config_json_text(config: &BootConfig) -> Result<String, BootConfigError> {
    config.validate()?;
    Ok(serde_json::to_string(config)
        .map_err(|error| {
            BootConfigError::new(format!(
                "web boot: boot config cannot be represented as JSON: {error}"
            ))
        })?
        .replace('<', "\\u003c"))
}

/// Render the non-executable boot configuration data element consumed by the
/// WASM client. This is deliberately not a `global` index-injection row: the
/// product CSP never executes inline JavaScript.
pub fn render_boot_config_element(config: &BootConfig) -> Result<String, BootConfigError> {
    Ok(format!(
        "<script id=\"{BOOT_CONFIG_ELEMENT_ID}\" type=\"application/json\">{}</script>",
        boot_config_json_text(config)?
    ))
}

fn validate_base_text(
    field: &str,
    value: &str,
    absolute_schemes: &[&str],
) -> Result<(), BootConfigError> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(BootConfigError::new(format!(
            "web boot: {field} must be a non-empty URL or document-relative reference"
        )));
    }
    if value.contains('#') || value.contains('?') {
        return Err(BootConfigError::new(format!(
            "web boot: {field} must not contain a query or fragment"
        )));
    }
    if let Ok(url) = Url::parse(value) {
        if !absolute_schemes.contains(&url.scheme()) {
            return Err(BootConfigError::new(format!(
                "web boot: {field} uses unsupported scheme {:?}",
                url.scheme()
            )));
        }
        validate_url_authority(field, &url)?;
    } else if value.starts_with("//") {
        return Err(BootConfigError::new(format!(
            "web boot: {field} must use an explicit scheme or a document-relative reference"
        )));
    } else if value.starts_with(|ch: char| ch.is_ascii_alphabetic()) && value.contains(':') {
        return Err(BootConfigError::new(format!(
            "web boot: {field} uses an unsupported or malformed scheme"
        )));
    }
    Ok(())
}

fn validate_url_authority(field: &str, url: &Url) -> Result<(), BootConfigError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(BootConfigError::new(format!(
            "web boot: {field} must not contain credentials"
        )));
    }
    if matches!(url.scheme(), "http" | "https" | "ws" | "wss") && url.host_str().is_none() {
        return Err(BootConfigError::new(format!(
            "web boot: {field} must contain a host"
        )));
    }
    Ok(())
}

/// Fully resolved boot configuration used by the application. All URLs are
/// absolute and carry no query, fragment, credentials, or trailing duplicate
/// separator policy decisions at call sites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBootConfig {
    /// Absolute HTTP(S) base whose path is the API channel (normally `/api`).
    pub api_base: String,
    /// Absolute HTTP(S) host/mount base corresponding to the oracle's
    /// `streamBaseUrl` input.
    pub stream_base_url: String,
    /// Absolute WS(S) base used for socket channels.
    pub web_socket_base: String,
    /// Absolute HTTP(S) base for complete document-relative asset references.
    pub asset_base: String,
    /// Explicit host-injected initial route, when present.
    pub initial_route: Option<InitialRoute>,
}

impl ResolvedBootConfig {
    /// The exact WebSocket URL oracle consumers open for the Gateway Mux.
    pub fn gateway_mux_url(&self) -> Result<String, BootConfigError> {
        websocket_url_for_path(&self.web_socket_base, GATEWAY_MUX_PATH)
    }
}

fn parse_document_base(document_base: &str) -> Result<Url, BootConfigError> {
    let url = Url::parse(document_base).map_err(|error| {
        BootConfigError::new(format!(
            "web boot: document base must be an absolute HTTP(S) URL: {error}"
        ))
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(BootConfigError::new(format!(
            "web boot: document base uses unsupported scheme {:?}",
            url.scheme()
        )));
    }
    validate_url_authority("document base", &url)?;
    Ok(url)
}

fn normalize_resolved_base(field: &str, url: Url) -> Result<String, BootConfigError> {
    if url.query().is_some() || url.fragment().is_some() {
        return Err(BootConfigError::new(format!(
            "web boot: {field} must not contain a query or fragment"
        )));
    }
    validate_url_authority(field, &url)?;
    let mut text = url.to_string();
    // URL text normalizes an empty HTTP path to `/`, while the browser oracle's
    // `URL.origin` text does not. Root bases use the oracle spelling; non-root
    // trailing separators are significant directory markers and are preserved.
    if url.path() == "/" && text.ends_with('/') {
        text.pop();
    }
    Ok(text)
}

fn resolve_http_base(
    field: &str,
    document: &Url,
    configured: Option<&str>,
    default: &str,
) -> Result<String, BootConfigError> {
    let reference = configured.unwrap_or(default);
    let url = document.join(reference).map_err(|error| {
        BootConfigError::new(format!("web boot: cannot resolve {field}: {error}"))
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(BootConfigError::new(format!(
            "web boot: {field} uses unsupported scheme {:?}",
            url.scheme()
        )));
    }
    normalize_resolved_base(field, url)
}

fn websocket_scheme(mut url: Url) -> Result<Url, BootConfigError> {
    let target = match url.scheme() {
        "https" | "wss" => "wss",
        "http" | "ws" => "ws",
        scheme => {
            return Err(BootConfigError::new(format!(
                "web boot: webSocketBase uses unsupported scheme {scheme:?}"
            )));
        }
    };
    url.set_scheme(target)
        .map_err(|_| BootConfigError::new("web boot: webSocketBase scheme cannot be converted"))?;
    Ok(url)
}

fn resolve_websocket_base(
    document: &Url,
    configured: Option<&str>,
    stream_base: &str,
) -> Result<String, BootConfigError> {
    if let Some(reference) = configured {
        let url = document.join(reference).map_err(|error| {
            BootConfigError::new(format!("web boot: cannot resolve webSocketBase: {error}"))
        })?;
        let url = websocket_scheme(url)?;
        return normalize_resolved_base("webSocketBase", url);
    }
    let stream = Url::parse(stream_base).map_err(|error| {
        BootConfigError::new(format!(
            "web boot: resolved streamBaseUrl is malformed: {error}"
        ))
    })?;
    let url = websocket_scheme(stream)?;
    normalize_resolved_base("webSocketBase", url)
}

/// Resolve one validated boot configuration against the document's effective
/// base URL. The document base is an input rather than a global so browser,
/// worker, and native-test carriers can each supply their own mount.
pub fn resolve_boot_config(
    document_base: &str,
    config: &BootConfig,
) -> Result<ResolvedBootConfig, BootConfigError> {
    config.validate()?;
    let document = parse_document_base(document_base)?;
    let api_base = resolve_http_base(
        "apiBase",
        &document,
        config.api_base.as_deref(),
        DEFAULT_API_BASE,
    )?;
    let stream_base_url = resolve_http_base(
        "streamBaseUrl",
        &document,
        config.stream_base_url.as_deref(),
        "./",
    )?;
    let web_socket_base = resolve_websocket_base(
        &document,
        config.web_socket_base.as_deref(),
        &stream_base_url,
    )?;
    let asset_base = resolve_http_base(
        "assetBase",
        &document,
        config.asset_base.as_deref(),
        DEFAULT_ASSET_BASE,
    )?;
    Ok(ResolvedBootConfig {
        api_base,
        stream_base_url,
        web_socket_base,
        asset_base,
        initial_route: config.initial_route.clone(),
    })
}

/// Resolve one logical WebSocket channel against an already absolute WS(S)
/// base. This mirrors `openConnectionWebSocket`: the leading slash is removed
/// before URL resolution so a host mounted below the origin retains its mount.
pub fn websocket_url_for_path(base: &str, path: &str) -> Result<String, BootConfigError> {
    if !path.starts_with('/') || path.len() == 1 {
        return Err(BootConfigError::new(format!(
            "web boot: WebSocket path must be an absolute logical channel, got {path:?}"
        )));
    }
    let base = Url::parse(base).map_err(|error| {
        BootConfigError::new(format!(
            "web boot: resolved webSocketBase is malformed: {error}"
        ))
    })?;
    if !matches!(base.scheme(), "ws" | "wss") {
        return Err(BootConfigError::new(format!(
            "web boot: resolved webSocketBase uses unsupported scheme {:?}",
            base.scheme()
        )));
    }
    let joined = base.join(&path[1..]).map_err(|error| {
        BootConfigError::new(format!("web boot: cannot resolve WebSocket path: {error}"))
    })?;
    Ok(joined.to_string())
}

fn valid_endpoint(endpoint: &str) -> bool {
    !endpoint.is_empty()
        && endpoint.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$' | '.' | '-'))
        })
}

/// Append one Typert endpoint beneath the API channel. Endpoint validation is
/// the oracle's `assertTarget` segment grammar.
pub fn api_url_for_endpoint(api_base: &str, endpoint: &str) -> Result<String, BootConfigError> {
    if !valid_endpoint(endpoint) {
        return Err(BootConfigError::new(format!(
            "web boot: invalid RPC endpoint {endpoint:?}"
        )));
    }
    let base = Url::parse(api_base).map_err(|error| {
        BootConfigError::new(format!("web boot: resolved apiBase is malformed: {error}"))
    })?;
    let mut directory = base.clone();
    let mut path = directory.path().to_owned();
    if !path.ends_with('/') {
        path.push('/');
    }
    directory.set_path(&path);
    let joined = directory.join(endpoint).map_err(|error| {
        BootConfigError::new(format!("web boot: cannot resolve RPC endpoint: {error}"))
    })?;
    Ok(joined.to_string())
}

fn valid_asset_reference(reference: &str) -> bool {
    !reference.is_empty()
        && !reference.starts_with('/')
        && !reference.starts_with('\\')
        && !reference.contains('\\')
        && !reference.contains('?')
        && !reference.contains('#')
        && reference
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// Resolve a complete asset reference such as
/// `plugins/@scope/pkg/assets/icon.png` against the configured asset base.
pub fn asset_url_for_reference(
    asset_base: &str,
    reference: &str,
) -> Result<String, BootConfigError> {
    if !valid_asset_reference(reference) {
        return Err(BootConfigError::new(format!(
            "web boot: invalid asset reference {reference:?}"
        )));
    }
    let base = Url::parse(asset_base).map_err(|error| {
        BootConfigError::new(format!(
            "web boot: resolved assetBase is malformed: {error}"
        ))
    })?;
    let mut directory = base;
    let mut path = directory.path().to_owned();
    if !path.ends_with('/') {
        path.push('/');
    }
    directory.set_path(&path);
    let joined = directory.join(reference).map_err(|error| {
        BootConfigError::new(format!("web boot: cannot resolve asset reference: {error}"))
    })?;
    Ok(joined.to_string())
}

fn put_route_part(
    workspace_id: &mut Option<String>,
    session_id: &mut Option<String>,
    key: &str,
    value: &str,
) -> Result<(), BootConfigError> {
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(BootConfigError::new(format!(
            "web boot: deep link {key} must be a non-empty identifier"
        )));
    }
    let target = if key == "workspace" || key == "workspaceId" {
        workspace_id
    } else {
        session_id
    };
    if let Some(existing) = target
        && existing != value
    {
        return Err(BootConfigError::new(format!(
            "web boot: deep link carries conflicting {key} values"
        )));
    }
    *target = Some(value.to_owned());
    Ok(())
}

fn merge_route_parts(
    workspace_id: &mut Option<String>,
    session_id: &mut Option<String>,
    next_workspace: Option<String>,
    next_session: Option<String>,
) -> Result<(), BootConfigError> {
    if let Some(value) = next_workspace {
        put_route_part(workspace_id, session_id, "workspace", &value)?;
    }
    if let Some(value) = next_session {
        put_route_part(workspace_id, session_id, "session", &value)?;
    }
    Ok(())
}

fn fragment_route(fragment: &str) -> Result<(Option<String>, Option<String>), BootConfigError> {
    let text = fragment
        .strip_prefix('#')
        .unwrap_or(fragment)
        .trim_matches('/');
    if text.is_empty() {
        return Ok((None, None));
    }
    let segments = text.split('/').collect::<Vec<_>>();
    let decode = |index: usize| -> Result<String, BootConfigError> {
        percent_decode_str(segments[index])
            .decode_utf8()
            .map_err(|error| {
                BootConfigError::new(format!(
                    "web boot: deep link fragment contains malformed percent-encoding: {error}"
                ))
            })
            .map(|text| text.into_owned())
    };
    match segments.as_slice() {
        ["workspace", workspace] if !workspace.is_empty() => {
            let _ = workspace;
            Ok((Some(decode(1)?), None))
        }
        ["session", session] if !session.is_empty() => {
            let _ = session;
            Ok((None, Some(decode(1)?)))
        }
        ["workspace", workspace, "session", session]
            if !workspace.is_empty() && !session.is_empty() =>
        {
            let _ = (workspace, session);
            Ok((Some(decode(1)?), Some(decode(3)?)))
        }
        ["workspace", ..] | ["session", ..] => Err(BootConfigError::new(
            "web boot: malformed workspace/session deep link fragment",
        )),
        _ => Ok((None, None)),
    }
}

/// Parse workspace/session deep-link data from a complete or document-relative
/// URL. Query parameters `workspace`/`workspaceId` and `session`/`sessionId`
/// compose; fragment forms are `#/workspace/<id>`, `#/session/<id>`, and
/// `#/workspace/<id>/session/<id>`.
pub fn parse_initial_route_location(
    location: &str,
) -> Result<Option<InitialRoute>, BootConfigError> {
    if location.trim().is_empty() {
        return Ok(None);
    }
    let parsed = Url::parse(location).or_else(|_| {
        Url::parse("http://dsh.invalid/")
            .expect("static deep-link base parses")
            .join(location)
    });
    let parsed = parsed.map_err(|error| {
        BootConfigError::new(format!(
            "web boot: cannot parse workspace/session deep link: {error}"
        ))
    })?;
    let mut workspace_id = None;
    let mut session_id = None;
    for (key, value) in parsed.query_pairs() {
        match key.as_ref() {
            "workspace" | "workspaceId" | "session" | "sessionId" => put_route_part(
                &mut workspace_id,
                &mut session_id,
                key.as_ref(),
                value.as_ref(),
            )?,
            _ => {}
        }
    }
    if let Some(fragment) = parsed.fragment() {
        let (fragment_workspace, fragment_session) = fragment_route(fragment)?;
        merge_route_parts(
            &mut workspace_id,
            &mut session_id,
            fragment_workspace,
            fragment_session,
        )?;
    }
    let route = if let Some(session_id) = session_id {
        Some(InitialRoute::Session {
            workspace_id,
            session_id,
        })
    } else {
        workspace_id.map(|workspace_id| InitialRoute::Workspace { workspace_id })
    };
    if let Some(route) = &route {
        route.validate()?;
    }
    Ok(route)
}

/// Read the injected config object out of a page-global map without requiring a
/// JavaScript host object in tests or native carriers.
pub fn boot_config_from_globals(
    globals: &BTreeMap<String, Value>,
) -> Result<Option<BootConfig>, BootConfigError> {
    globals
        .get(BOOT_CONFIG_GLOBAL)
        .map(parse_boot_config)
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn config_round_trips_camel_case_wire_fields() {
        let config = BootConfig {
            api_base: Some("api".into()),
            stream_base_url: Some("http://127.0.0.1:3080".into()),
            web_socket_base: None,
            asset_base: Some("./".into()),
            asset_manifest: None,
            initial_route: Some(InitialRoute::Session {
                workspace_id: Some("ws".into()),
                session_id: "s".into(),
            }),
        };
        let value = serde_json::to_value(&config).unwrap();
        assert_eq!(
            value,
            json!({
                "apiBase": "api",
                "streamBaseUrl": "http://127.0.0.1:3080",
                "assetBase": "./",
                "initialRoute": {"kind":"session","workspaceId":"ws","sessionId":"s"},
            })
        );
        assert_eq!(parse_boot_config(&value).unwrap(), config);
    }

    #[test]
    fn shorthand_route_wire_is_accepted_and_validated() {
        let config = parse_boot_config(&json!({
            "initialRoute": {"workspaceId": "w", "sessionId": "s"}
        }))
        .unwrap();
        assert_eq!(
            config.initial_route,
            Some(InitialRoute::Session {
                workspace_id: Some("w".into()),
                session_id: "s".into(),
            })
        );
        assert!(
            parse_boot_config(&json!({"initialRoute":{"kind":"home","sessionId":"s"}})).is_err()
        );
    }

    #[test]
    fn bases_resolve_against_the_effective_document_mount() {
        let resolved = resolve_boot_config(
            "https://example.test/mount/",
            &BootConfig {
                stream_base_url: Some("https://host.test/inner/".into()),
                ..BootConfig::default()
            },
        )
        .unwrap();
        assert_eq!(resolved.api_base, "https://example.test/mount/api");
        assert_eq!(resolved.stream_base_url, "https://host.test/inner/");
        assert_eq!(resolved.web_socket_base, "wss://host.test/inner/");
        assert_eq!(resolved.asset_base, "https://example.test/mount/");
    }

    #[test]
    fn websocket_resolution_preserves_host_mount_like_the_oracle() {
        assert_eq!(
            websocket_url_for_path("wss://host.test/inner/", "/api/remote.mux").unwrap(),
            "wss://host.test/inner/api/remote.mux"
        );
        assert!(websocket_url_for_path("wss://host.test", "api/remote.mux").is_err());
    }

    #[test]
    fn endpoint_and_asset_urls_validate_their_references() {
        assert_eq!(
            api_url_for_endpoint("http://host/api", "workspaceFiles/read").unwrap(),
            "http://host/api/workspaceFiles/read"
        );
        assert!(api_url_for_endpoint("http://host/api", "../secret").is_err());
        assert_eq!(
            asset_url_for_reference(
                "http://host/mount/",
                "plugins/@scope/pkg/assets/icon%20a.png"
            )
            .unwrap(),
            "http://host/mount/plugins/@scope/pkg/assets/icon%20a.png"
        );
        assert!(asset_url_for_reference("http://host", "/plugins/x").is_err());
    }

    #[test]
    fn malformed_or_cross_scheme_bases_fail_loudly() {
        for value in [
            json!({"apiBase":"javascript:alert(1)"}),
            json!({"apiBase":"api?x=1"}),
            json!({"streamBaseUrl":"http://user@host"}),
            json!({"assetBase":""}),
        ] {
            assert!(parse_boot_config(&value).is_err(), "{value}");
        }
    }

    #[test]
    fn data_element_json_round_trips_and_escapes_script_termination() {
        let config = BootConfig {
            api_base: Some("api".into()),
            stream_base_url: Some("https://host.test".into()),
            web_socket_base: None,
            asset_base: Some("./".into()),
            asset_manifest: Some(AssetManifest {
                glue_js: "dsh_client_web-abc123.js".into(),
                wasm: "dsh_client_web_bg-abc123.wasm".into(),
                css: vec!["dsh_client_web-abc123.css".into()],
            }),
            initial_route: Some(InitialRoute::Workspace {
                workspace_id: "w</script>".into(),
            }),
        };
        let text = boot_config_json_text(&config).unwrap();
        assert!(!text.contains("</script>"));
        assert!(text.contains("assetManifest"));
        assert_eq!(parse_boot_config_text(&text).unwrap(), config);
        let element = render_boot_config_element(&config).unwrap();
        assert!(element.starts_with("<script id=\"dsh-boot-config\" type=\"application/json\">"));
    }

    #[test]
    fn boot_config_text_and_manifest_are_bounded_and_strict() {
        assert!(parse_boot_config_text("").is_err());
        assert!(
            parse_boot_config_text(&format!("{{{}json", " ".repeat(MAX_BOOT_CONFIG_BYTES)))
                .is_err()
        );
        assert!(parse_boot_config_text(r#"{"api_base":"/api"}"#).is_err());
        let mut config = BootConfig {
            asset_manifest: Some(AssetManifest {
                glue_js: "../glue.js".into(),
                wasm: "app.wasm".into(),
                css: vec!["app.css".into()],
            }),
            ..BootConfig::default()
        };
        assert!(config.validate().is_err());
        config.asset_manifest = Some(AssetManifest {
            glue_js: "app.js".into(),
            wasm: "app.wasm".into(),
            css: vec!["app.css".repeat(MAX_ASSET_REFERENCE_BYTES)],
        });
        assert!(config.validate().is_err());
    }

    #[test]
    fn deep_links_parse_query_and_fragment_forms() {
        assert_eq!(
            parse_initial_route_location("https://host/app/?workspace=w1&session=s1").unwrap(),
            Some(InitialRoute::Session {
                workspace_id: Some("w1".into()),
                session_id: "s1".into(),
            })
        );
        assert_eq!(
            parse_initial_route_location("/#/workspace/w%20one/session/s%2F1").unwrap(),
            Some(InitialRoute::Session {
                workspace_id: Some("w one".into()),
                session_id: "s/1".into(),
            })
        );
        assert_eq!(
            parse_initial_route_location("#/session/solo").unwrap(),
            Some(InitialRoute::Session {
                workspace_id: None,
                session_id: "solo".into(),
            })
        );
        assert!(parse_initial_route_location("?workspace=a&workspaceId=b").is_err());
    }
}

use super::styling::{InlineStyleViolation, validate_no_inline_styles};
use crate::units::u143c::IndexInjection;

/// Validate security-sensitive rows before a product adapter applies them.
///
/// The wire interpreter continues to understand legacy/static-worker `style`
/// rows, but the product shell must never execute them: styles are compiled
/// into the external asset declared by the shell entry.
pub fn validate_product_injections(rows: &[IndexInjection]) -> Result<(), InlineStyleViolation> {
    validate_no_inline_styles(rows)
}
