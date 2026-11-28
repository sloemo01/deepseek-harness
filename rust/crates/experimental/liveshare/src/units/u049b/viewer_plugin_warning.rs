//! Viewer-facing notice when a plugin reaches an owner-only route.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dsh_ui_prelude::{
    ActiveTheme, Locale, div,
    gpui::{
        Context, InteractiveElement, IntoElement, MouseButton, ParentElement, Render, SharedString,
        Styled, Window,
    },
    px,
};
use serde_json::Value;

use crate::units::u049a::liveshare_t;

/// Stable owner-route refusal code named by LiveShare.
pub const OWNER_ROUTE_NOT_SHARED: &str = "owner-route-not-shared";

/// Read the plugin segment of one owner-only Fetch route. `input` is the exact URL spelling
/// (relative or absolute) and `current_url` is the page URL against which Fetch resolves it.
pub fn plugin_of(input: &str, current_url: &str) -> Option<String> {
    let base = reqwest::Url::parse(current_url).ok()?;
    let url = reqwest::Url::parse(input)
        .or_else(|_| base.join(input))
        .ok()?;
    if url.origin() != base.origin() || !url.path().starts_with("/api/") {
        return None;
    }
    url.path()
        .split('/')
        .nth(2)
        .filter(|plugin| !plugin.is_empty())
        .map(str::to_owned)
}

/// Read the plugin segment of one channel-relative RPC endpoint.
pub fn plugin_of_endpoint(endpoint: &str) -> Option<String> {
    endpoint
        .split('/')
        .next()
        .filter(|plugin| !plugin.is_empty())
        .map(str::to_owned)
}

/// Whether one response body is LiveShare's owner-route refusal.
pub fn owner_route_refused_body(status: u16, body: &Value) -> bool {
    status == 403 && body.get("error").and_then(Value::as_str) == Some(OWNER_ROUTE_NOT_SHARED)
}

/// Async exact form for a response body the transport already cloned/read.
pub async fn owner_route_refused(status: u16, body: Result<Value, String>) -> bool {
    match body {
        Ok(body) => owner_route_refused_body(status, &body),
        Err(_) => false,
    }
}

/// Whether one RPC failure carries the owner-route refusal. String errors correspond to the
/// browser `Error.message` branch; structured values correspond to `JSON.stringify(error)`.
pub fn is_owner_route_failure_text(message: &str) -> bool {
    message.contains(OWNER_ROUTE_NOT_SHARED)
}

pub fn is_owner_route_failure_json(error: &Value) -> bool {
    serde_json::to_string(error)
        .map(|encoded| encoded.contains(OWNER_ROUTE_NOT_SHARED))
        .unwrap_or(false)
}

pub fn is_owner_route_failure(error_text: Option<&str>, error_json: Option<&Value>) -> bool {
    error_text.is_some_and(is_owner_route_failure_text)
        || error_json.is_some_and(is_owner_route_failure_json)
}

/// The one visual notice for a plugin. Geometry and colors mirror the browser inline style.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerPluginNotice {
    pub plugin: String,
    pub text: String,
    pub dismiss_label: String,
}

/// Page-level once-only notice registry. Dismissing a notice does not re-arm it; only page
/// disposal clears the announced set, matching the module-level browser store.
#[derive(Default)]
pub struct ViewerPluginWarningCenter {
    announced: Mutex<HashSet<String>>,
    notices: Mutex<Vec<ViewerPluginNotice>>,
}

impl ViewerPluginWarningCenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Announce one plugin at most once on this page. Returns the new notice when shown.
    pub fn report(&self, plugin: &str, locale: Locale) -> Option<ViewerPluginNotice> {
        {
            let mut announced = self
                .announced
                .lock()
                .expect("plugin warning registry poisoned");
            if !announced.insert(plugin.to_owned()) {
                return None;
            }
        }
        let notice = ViewerPluginNotice {
            plugin: plugin.to_owned(),
            text: liveshare_t(locale, "viewer.pluginUnsupported", &[("plugin", plugin)]),
            dismiss_label: liveshare_t(locale, "viewer.dismiss", &[]),
        };
        self.notices
            .lock()
            .expect("plugin warning notices poisoned")
            .push(notice.clone());
        Some(notice)
    }

    pub fn dismiss(&self, plugin: &str) -> bool {
        let mut notices = self
            .notices
            .lock()
            .expect("plugin warning notices poisoned");
        let before = notices.len();
        notices.retain(|notice| notice.plugin != plugin);
        notices.len() != before
    }

    pub fn notices(&self) -> Vec<ViewerPluginNotice> {
        self.notices
            .lock()
            .expect("plugin warning notices poisoned")
            .clone()
    }

    /// Page disposal removes notices and re-arms the one-page announcement set.
    pub fn dispose(&self) {
        self.notices
            .lock()
            .expect("plugin warning notices poisoned")
            .clear();
        self.announced
            .lock()
            .expect("plugin warning registry poisoned")
            .clear();
    }
}

/// Observe one decoded fetch response and report its plugin when it is the stable refusal.
pub fn observe_fetch_response(
    center: &ViewerPluginWarningCenter,
    input: &str,
    current_url: &str,
    status: u16,
    body: &Value,
    locale: Locale,
) -> Option<ViewerPluginNotice> {
    if !owner_route_refused_body(status, body) {
        return None;
    }
    let plugin = plugin_of(input, current_url)?;
    center.report(&plugin, locale)
}

/// Observe one logical RPC result, whether returned as a structured failure or thrown text.
pub fn observe_rpc_failure(
    center: &ViewerPluginWarningCenter,
    endpoint: &str,
    error_text: Option<&str>,
    error_json: Option<&Value>,
    locale: Locale,
) -> Option<ViewerPluginNotice> {
    if !is_owner_route_failure(error_text, error_json) {
        return None;
    }
    let plugin = plugin_of_endpoint(endpoint)?;
    center.report(&plugin, locale)
}

/// One structured or textual RPC failure. The text arm is the native equivalent of an
/// `Error.message`; the JSON arm is the object branch the browser observer stringifies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewerRpcFailure {
    pub text: Option<String>,
    pub json: Option<Value>,
}

impl ViewerRpcFailure {
    pub fn owner_route_refusal(&self) -> bool {
        is_owner_route_failure(self.text.as_deref(), self.json.as_ref())
    }
}

/// The logical result a Connection RPC returns. `ok: false` is a returned failure, distinct
/// from the `Err` promise/transport branch.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerRpcCallResult {
    pub ok: bool,
    pub value: Option<Value>,
    pub error: Option<ViewerRpcFailure>,
}

/// Narrow logical-RPC seam a native Connection adapter exposes to the warning observer. The
/// adapter owns channel framing, payload encoding, abort signals, and whether a failure is a
/// returned result or a thrown/transport failure; this wrapper must not alter any of them.
#[async_trait]
pub trait ViewerRpcTransport: Send + Sync {
    async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
    ) -> Result<ViewerRpcCallResult, ViewerRpcFailure>;
}

/// RPC wrapper preserving every success/failure value while reporting the stable refusal once.
/// It is the native equivalent of monkey-patching `rpc.call`; installation/restoration of the
/// patched method belongs to the connection owner because Rust has no mutable global RPC object.
pub struct ViewerWarningRpc<T> {
    pub inner: T,
    pub center: Arc<ViewerPluginWarningCenter>,
    pub locale: Locale,
}

#[async_trait]
impl<T: ViewerRpcTransport> ViewerRpcTransport for ViewerWarningRpc<T> {
    async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
    ) -> Result<ViewerRpcCallResult, ViewerRpcFailure> {
        match self.inner.call(channel, endpoint, payload).await {
            Ok(result) => {
                if !result.ok
                    && result
                        .error
                        .as_ref()
                        .is_some_and(ViewerRpcFailure::owner_route_refusal)
                    && let Some(plugin) = plugin_of_endpoint(endpoint)
                {
                    self.center.report(&plugin, self.locale);
                }
                Ok(result)
            }
            Err(error) => {
                if error.owner_route_refusal()
                    && let Some(plugin) = plugin_of_endpoint(endpoint)
                {
                    self.center.report(&plugin, self.locale);
                }
                Err(error)
            }
        }
    }
}

/// Transport response face a native fetch observer consumes after the real transport answers.
#[derive(Clone, Debug)]
pub struct ViewerFetchResponse {
    pub status: u16,
    pub body: Result<Value, String>,
}

/// Narrow fetch seam: native shells wrap their existing same-origin owner API transport here.
#[async_trait]
pub trait ViewerFetchTransport: Send + Sync {
    async fn fetch(&self, input: &str) -> Result<ViewerFetchResponse, String>;
}

/// Fetch wrapper preserving pass-through behavior while noticing owner-only plugin refusals.
pub struct ViewerWarningFetch<T> {
    pub inner: T,
    pub current_url: String,
    pub center: Arc<ViewerPluginWarningCenter>,
    pub locale: Locale,
}

#[async_trait]
impl<T: ViewerFetchTransport> ViewerFetchTransport for ViewerWarningFetch<T> {
    async fn fetch(&self, input: &str) -> Result<ViewerFetchResponse, String> {
        let response = self.inner.fetch(input).await?;
        if let Ok(body) = &response.body {
            observe_fetch_response(
                &self.center,
                input,
                &self.current_url,
                response.status,
                body,
                self.locale,
            );
        }
        Ok(response)
    }
}

/// One live native notice list. Position is fixed at right 16/bottom 16 with the same max
/// width, padding, radius, border, shadow-like elevation, font size, and line height.
pub struct ViewerPluginWarningsView {
    pub center: Arc<ViewerPluginWarningCenter>,
    pub locale: Locale,
}

impl Render for ViewerPluginWarningsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let mut column = div()
            .absolute()
            .right(px(16.0))
            .bottom(px(16.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .max_w(px(360.0));
        let entity = cx.entity();
        for notice in self.center.notices() {
            let center = self.center.clone();
            let entity = entity.clone();
            let plugin = notice.plugin.clone();
            column = column.child(
                div()
                    .id(SharedString::from(format!(
                        "liveshare-plugin-warning-{}",
                        notice.plugin
                    )))
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .py(px(10.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(palette.alias_bg_layer_2)
                    .text_color(palette.alias_label_primary)
                    .border(px(1.0))
                    .border_color(palette.alias_border_l2)
                    .shadow_md()
                    .text_size(px(12.0))
                    .line_height(px(17.4))
                    .child(div().flex_1().child(notice.text.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "liveshare-plugin-warning-close-{}",
                                notice.plugin
                            )))
                            .cursor_pointer()
                            .text_color(palette.alias_label_secondary)
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let center = center.clone();
                                let plugin = plugin.clone();
                                let _ = entity.update(cx, |_, cx| {
                                    center.dismiss(&plugin);
                                    cx.notify();
                                });
                            })
                            .child("×"),
                    ),
            );
        }
        column
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fetch_route_plugin_requires_same_origin_and_nonempty_segment() {
        let page = "https://relay.example/base/page?x=1";
        assert_eq!(
            plugin_of("/api/timeline/watch", page).as_deref(),
            Some("timeline")
        );
        assert_eq!(
            plugin_of("https://relay.example/api/files/read", page).as_deref(),
            Some("files")
        );
        assert_eq!(
            plugin_of("https://other.example/api/files/read", page),
            None
        );
        assert_eq!(plugin_of("/api/", page), None);
        assert_eq!(plugin_of("/other/timeline/watch", page), None);
        assert_eq!(plugin_of("::not-a-url", page), None);
    }

    #[test]
    fn rpc_endpoint_plugin_is_first_nonempty_segment() {
        assert_eq!(
            plugin_of_endpoint("timeline/watch").as_deref(),
            Some("timeline")
        );
        assert_eq!(plugin_of_endpoint("/timeline/watch"), None);
        assert_eq!(plugin_of_endpoint(""), None);
    }

    #[test]
    fn refusal_detection_requires_status_and_stable_code() {
        assert!(owner_route_refused_body(
            403,
            &json!({"error":"owner-route-not-shared"})
        ));
        assert!(!owner_route_refused_body(
            200,
            &json!({"error":"owner-route-not-shared"})
        ));
        assert!(!owner_route_refused_body(403, &json!({"error":"other"})));
        assert!(is_owner_route_failure_json(
            &json!({"message":"owner-route-not-shared"})
        ));
        assert!(!is_owner_route_failure_json(
            &json!({"message":"not shared"})
        ));
    }

    struct FakeRpc;

    #[async_trait]
    impl ViewerRpcTransport for FakeRpc {
        async fn call(
            &self,
            _channel: &str,
            endpoint: &str,
            _payload: Value,
        ) -> Result<ViewerRpcCallResult, ViewerRpcFailure> {
            if endpoint == "returned/failure" {
                Ok(ViewerRpcCallResult {
                    ok: false,
                    value: None,
                    error: Some(ViewerRpcFailure {
                        text: Some("owner-route-not-shared".into()),
                        json: None,
                    }),
                })
            } else {
                Err(ViewerRpcFailure {
                    text: None,
                    json: Some(json!({"message":"owner-route-not-shared"})),
                })
            }
        }
    }

    #[tokio::test]
    async fn rpc_wrapper_notices_returned_and_thrown_refusals_once_each() {
        let center = Arc::new(ViewerPluginWarningCenter::new());
        let rpc = ViewerWarningRpc {
            inner: FakeRpc,
            center: center.clone(),
            locale: Locale::En,
        };
        let returned = rpc
            .call("owner", "returned/failure", Value::Null)
            .await
            .expect("returned result stays returned");
        assert!(!returned.ok);
        assert!(
            rpc.call("owner", "thrown/failure", Value::Null)
                .await
                .is_err()
        );
        assert!(
            rpc.call("owner", "returned/failure", Value::Null)
                .await
                .is_ok()
        );
        assert_eq!(center.notices().len(), 2);
    }

    #[test]
    fn center_announces_once_and_disposal_rearms() {
        let center = ViewerPluginWarningCenter::new();
        assert!(center.report("timeline", Locale::En).is_some());
        assert!(center.report("timeline", Locale::En).is_none());
        assert!(center.report("other", Locale::En).is_some());
        assert_eq!(center.notices().len(), 2);
        assert!(center.dismiss("timeline"));
        assert!(center.report("timeline", Locale::En).is_none());
        center.dispose();
        assert!(center.notices().is_empty());
        assert!(center.report("timeline", Locale::En).is_some());
    }
}
