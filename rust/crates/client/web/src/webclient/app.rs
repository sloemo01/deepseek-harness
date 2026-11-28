//! Concrete browser composition application shell.
//!
//! The shell owns the static manifest, module lifecycle, slot registry, and
//! activation diagnostics. It does not own feature business objects: feature
//! plugins publish those through services and slots during activation.

use std::rc::Rc;

use serde_json::Value;

use super::composition::{
    BrowserCompositionContext, BrowserModuleRegistry, BrowserPlugin, PluginActivation,
    PluginLifecycleState, declare_shell_root_slots, install_chat_shell_features,
    install_interaction_feature_declarations, static_browser_manifest,
};

/// User-visible boot state of the composed browser client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserCompositionStatus {
    Created,
    Active,
    Failed(Vec<String>),
    Disposed,
}

/// One activation diagnostic row projected for boot UI/log collection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivationDiagnostic {
    pub plugin: String,
    pub severity: &'static str,
    pub message: String,
}

/// Native browser application composition root. WASM hosts construct this on
/// the single browser thread; native GPUI hosts construct it on the UI thread.
pub struct BrowserClientComposition {
    pub context: BrowserCompositionContext,
    pub registry: BrowserModuleRegistry,
    pub status: BrowserCompositionStatus,
    boot_app: Option<BrowserApp>,
    initial_route: Option<InitialRoute>,
}

impl BrowserClientComposition {
    pub fn new() -> Self {
        Self {
            context: BrowserCompositionContext::new(),
            registry: BrowserModuleRegistry::new(),
            status: BrowserCompositionStatus::Created,
            boot_app: None,
            initial_route: None,
        }
    }

    /// Attach the validated boot application state before activation. The
    /// composition consumes its workspace/session deep link exactly once during
    /// activation and keeps the transport/asset resolver available to the boot
    /// host through [`BrowserApp::transport_hooks`].
    pub fn attach_boot_app(&mut self, app: BrowserApp) {
        self.boot_app = Some(app);
    }

    /// Boot application state attached by the host, when present.
    pub fn boot_app(&self) -> Option<&BrowserApp> {
        self.boot_app.as_ref()
    }

    /// Startup route consumed at activation. Later remounts read this consumed
    /// composition value rather than re-consuming browser boot state.
    pub fn initial_route(&self) -> Option<&InitialRoute> {
        self.initial_route.as_ref()
    }

    /// Install the static shell graph. The root shell entry declares exactly the
    /// shell-owned slots under which feature plugins contribute.
    pub fn install_shell(&mut self) -> Result<(), String> {
        declare_shell_root_slots(&mut self.context).map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Register the statically linked Chat feature migration. Feature activation
    /// remains represented in diagnostics because rows owned by not-yet-active
    /// sibling features must fail loudly rather than disappear.
    pub fn install_static_chat_features(&mut self) -> Vec<String> {
        let report = install_chat_shell_features(&mut self.context);
        let interaction_report = install_interaction_feature_declarations(&mut self.context);
        let mut diagnostics = report.failures;
        diagnostics.extend(interaction_report.failures);
        diagnostics.push(format!(
            "web boot: ui-chat installed {} slot registrations and {} factories",
            report.registered, report.factories
        ));
        diagnostics.push(format!(
            "web boot: interactions installed {} slot registrations and {} factories",
            interaction_report.registered, interaction_report.factories
        ));
        diagnostics
    }

    /// Register one manifest-backed plugin implementation. The row identity and
    /// dependency list must come from `static_browser_manifest`; implementations
    /// are concrete statically linked modules in native/WASM assembly.
    pub fn register_plugin(&mut self, plugin: BrowserPlugin) -> Result<(), String> {
        let id = plugin.id.clone();
        if !static_browser_manifest().iter().any(|row| row.id == id) {
            return Err(format!(
                "web boot: {id} is absent from the static browser manifest"
            ));
        }
        self.registry
            .register(plugin)
            .map_err(|error| error.message)
    }

    /// Activate all registered static plugins and install statically linked shell
    /// feature declarations. This function is synchronous because WASM module
    /// factories are statically linked; asynchronous bundle loading remains in
    /// the u143c adapter lane above this composition root.
    pub fn activate(&mut self) {
        if let Some(app) = &mut self.boot_app {
            self.initial_route = app.consume_initial_route();
        }
        if let Err(error) = self.install_shell() {
            self.status = BrowserCompositionStatus::Failed(vec![error]);
            return;
        }
        let mut diagnostics = self.install_static_chat_features();
        diagnostics.extend(self.registry.activate_all(&mut self.context));
        let failed = self
            .registry
            .diagnostics_report()
            .into_iter()
            .collect::<Vec<_>>();
        if failed.is_empty() {
            self.status = BrowserCompositionStatus::Active;
        } else {
            self.status = BrowserCompositionStatus::Failed(failed);
        }
        for diagnostic in diagnostics {
            self.context.warn(diagnostic);
        }
    }

    pub fn active_plugins(&self) -> Vec<String> {
        static_browser_manifest()
            .iter()
            .filter(|row| self.registry.state(row.id) == Some(PluginLifecycleState::Active))
            .map(|row| row.id.to_owned())
            .collect()
    }

    /// Dispose active plugin effects newest-first. Slot registrations installed
    /// through registration handles are disposed by their feature plugins; the
    /// static shell root remains a composition artifact until the whole context drops.
    pub fn shutdown(&mut self) {
        self.registry.shutdown();
        self.status = BrowserCompositionStatus::Disposed;
    }
}

impl Default for BrowserClientComposition {
    fn default() -> Self {
        Self::new()
    }
}

/// Convenience plugin constructor for statically linked feature modules.
pub fn static_plugin(
    id: &str,
    apply: impl Fn(&mut BrowserCompositionContext) -> Result<PluginActivation, String> + 'static,
) -> Result<BrowserPlugin, String> {
    let Some(row) = static_browser_manifest()
        .into_iter()
        .find(|row| row.id == id)
    else {
        return Err(format!(
            "web boot: {id} is absent from the static browser manifest"
        ));
    };
    Ok(BrowserPlugin {
        id: row.id.into(),
        inject: row.inject.iter().map(|service| (*service).into()).collect(),
        provides: Vec::new(),
        apply: Rc::new(apply),
    })
}

use crate::units::u143c::TransportHooks;

use super::boot::{
    AssetManifest, BootConfig, BootConfigError, InitialRoute, ResolvedBootConfig,
    api_url_for_endpoint, asset_url_for_reference, boot_config_from_globals, parse_boot_config,
    parse_boot_config_text, parse_initial_route_location, resolve_boot_config,
    websocket_url_for_path,
};

/// Boot-config-backed asset resolver consumable by the client boot transport seam.
///
/// The resolver is a plain platform-neutral value rather than a browser global
/// callback. Native module-system adapters decide whether to invoke it
/// synchronously or wrap it in their asynchronous asset-loading surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootAssetResolver {
    asset_base: String,
}

impl BootAssetResolver {
    /// Resolve one complete package/static asset reference.
    pub fn resolve(&self, reference: &str) -> Result<String, BootConfigError> {
        asset_url_for_reference(&self.asset_base, reference)
    }
}

/// Browser client state initialized from the host-injected boot configuration.
///
/// The initial route is consumed exactly once. Ordinary startup restoration and
/// later navigation therefore cannot accidentally reapply a stale deep link when
/// a renderer remounts or reconnects.
#[derive(Clone, Debug)]
pub struct BrowserApp {
    boot: ResolvedBootConfig,
    asset_manifest: Option<AssetManifest>,
    pending_initial_route: Option<InitialRoute>,
}

impl BrowserApp {
    /// Validate and resolve a boot config with no supplemental document-location
    /// deep link. Prefer [`Self::with_location`] for a real browser page.
    pub fn new(document_base: &str, config: &BootConfig) -> Result<Self, BootConfigError> {
        Self::from_resolved(document_base, config, None)
    }

    /// Validate and resolve the raw `__DSH_BOOT_CONFIG__` value.
    pub fn from_wire(document_base: &str, wire: &Value) -> Result<Self, BootConfigError> {
        Self::new(document_base, &parse_boot_config(wire)?)
    }

    /// Validate and resolve a boot config, then apply deep-link routing from
    /// the page URL when the host did not already inject an explicit route.
    /// Explicit host config wins because it is the authenticated host's routing
    /// decision; URL parameters are only a compatibility/deep-link input.
    pub fn with_location(
        document_base: &str,
        location: &str,
        config: &BootConfig,
    ) -> Result<Self, BootConfigError> {
        let linked = parse_initial_route_location(location)?;
        Self::from_resolved(document_base, config, linked)
    }

    /// Validate and resolve raw boot JSON together with the page URL.
    pub fn with_location_wire(
        document_base: &str,
        location: &str,
        wire: &Value,
    ) -> Result<Self, BootConfigError> {
        Self::with_location(document_base, location, &parse_boot_config(wire)?)
    }

    /// Validate and resolve the serialized boot-config data element together
    /// with the page URL.
    pub fn with_location_text(
        document_base: &str,
        location: &str,
        text: &str,
    ) -> Result<Self, BootConfigError> {
        Self::with_location(document_base, location, &parse_boot_config_text(text)?)
    }

    /// Construct from page-global JSON such as a test or WASM adapter's global
    /// map. A missing boot config selects document-relative defaults rather
    /// than silently disabling routing.
    pub fn from_globals(
        document_base: &str,
        location: Option<&str>,
        globals: &std::collections::BTreeMap<String, Value>,
    ) -> Result<Self, BootConfigError> {
        let config = boot_config_from_globals(globals)?.unwrap_or_default();
        match location {
            Some(location) => Self::with_location(document_base, location, &config),
            None => Self::new(document_base, &config),
        }
    }

    fn from_resolved(
        document_base: &str,
        config: &BootConfig,
        linked_route: Option<InitialRoute>,
    ) -> Result<Self, BootConfigError> {
        let boot = resolve_boot_config(document_base, config)?;
        let pending_initial_route = match (&boot.initial_route, linked_route) {
            (Some(route), _) => Some(route.clone()),
            (None, linked) => linked,
        };
        Ok(Self {
            boot,
            asset_manifest: config.asset_manifest.clone(),
            pending_initial_route,
        })
    }

    /// Fully resolved host transport and asset bases.
    pub fn boot_config(&self) -> &ResolvedBootConfig {
        &self.boot
    }

    /// Generated immutable browser-artifact manifest, when the served WASM
    /// document declared one.
    pub fn asset_manifest(&self) -> Option<&AssetManifest> {
        self.asset_manifest.as_ref()
    }

    /// The pending initial route without consuming it.
    pub fn initial_route(&self) -> Option<&InitialRoute> {
        self.pending_initial_route.as_ref()
    }

    /// Consume the startup workspace/session route exactly once.
    pub fn consume_initial_route(&mut self) -> Option<InitialRoute> {
        self.pending_initial_route.take()
    }

    /// Absolute unary API channel passed as `channel` to the browser Fetch carrier.
    pub fn unary_channel(&self) -> &str {
        &self.boot.api_base
    }

    /// Absolute URL for one Typert/Remote unary endpoint beneath the API channel.
    pub fn api_url(&self, endpoint: &str) -> Result<String, BootConfigError> {
        api_url_for_endpoint(&self.boot.api_base, endpoint)
    }

    /// Absolute URL for one logical WebSocket channel beneath the host mount.
    pub fn web_socket_url(&self, path: &str) -> Result<String, BootConfigError> {
        websocket_url_for_path(&self.boot.web_socket_base, path)
    }

    /// Gateway Mux socket URL used by the Remote event generation carrier.
    pub fn gateway_mux_url(&self) -> Result<String, BootConfigError> {
        self.web_socket_url(super::boot::GATEWAY_MUX_PATH)
    }

    /// Construct the browser WebSocket mux at this app's resolved Gateway URL.
    #[cfg(target_arch = "wasm32")]
    pub fn web_socket_mux(
        &self,
        wait_for_reconnect: bool,
    ) -> Result<crate::webclient::transport::websocket::BrowserWebSocketMux, BootConfigError> {
        Ok(
            crate::webclient::transport::websocket::BrowserWebSocketMux::new(
                self.gateway_mux_url()?,
                wait_for_reconnect,
            ),
        )
    }

    /// Absolute URL for one complete package/static asset reference.
    pub fn asset_url(&self, reference: &str) -> Result<String, BootConfigError> {
        asset_url_for_reference(&self.boot.asset_base, reference)
    }

    /// Asset resolver backed by this app's validated boot configuration.
    pub fn asset_resolver(&self) -> BootAssetResolver {
        BootAssetResolver {
            asset_base: self.boot.asset_base.clone(),
        }
    }

    /// Transport seam passed into client boot/module composition. Bundle
    /// loading remains owned by its transport lane; this lane supplies only the
    /// asset-resolution half of the seam.
    pub fn transport_hooks<L>(&self) -> TransportHooks<L, BootAssetResolver> {
        TransportHooks {
            load_bundle: None,
            resolve_asset: Some(self.asset_resolver()),
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod browser_boot {
    use super::BrowserApp;
    use crate::webclient::boot::{BOOT_CONFIG_ELEMENT_ID, BootConfig, BootConfigError};

    fn js_error(operation: &str, error: wasm_bindgen::JsValue) -> BootConfigError {
        BootConfigError(format!("web boot: {operation} failed: {error:?}")).into()
    }

    /// Read the served document's boot data and construct the application routing
    /// state consumed by the WASM composition host. An absent data element selects
    /// the document-relative defaults; a present malformed element fails loudly.
    pub fn read_browser_app() -> Result<BrowserApp, BootConfigError> {
        let window = web_sys::window()
            .ok_or_else(|| BootConfigError("web boot: browser window is unavailable".into()))?;
        let document = window
            .document()
            .ok_or_else(|| BootConfigError("web boot: browser document is unavailable".into()))?;
        let config = match document.get_element_by_id(BOOT_CONFIG_ELEMENT_ID) {
            Some(element) => {
                let node: &web_sys::Node = element.as_ref();
                crate::webclient::boot::parse_boot_config_text(
                    &node.text_content().unwrap_or_default(),
                )?
            }
            None => BootConfig::default(),
        };
        let location = window
            .location()
            .href()
            .map_err(|error| js_error("location.href", error))?;
        let document_node: &web_sys::Node = document.as_ref();
        let document_base = document_node
            .base_uri()
            .map_err(|error| js_error("document.baseURI", error))?
            .unwrap_or_else(|| location.clone());
        BrowserApp::with_location(&document_base, &location, &config)
    }
}

#[cfg(target_arch = "wasm32")]
pub use browser_boot::read_browser_app;

use super::accessibility::{AccessibilityNode, LiveRegion, SemanticRole};
use super::locale::{BrowserCopyKey, BrowserLocalizer};
use crate::units::u143c::{Copy, Progress};
use dsh_ui_prelude::gpui::SharedString;

/// Localized semantic metadata for conversation navigation chrome.
pub fn navigation_accessibility(localizer: &BrowserLocalizer) -> AccessibilityNode {
    AccessibilityNode::labelled(
        SemanticRole::Navigation,
        BrowserCopyKey::TurnNavigationLabel,
        localizer.text(BrowserCopyKey::TurnNavigationLabel),
    )
}

/// Project boot progress into semantic nodes. Boot copy itself remains the
/// fixed pre-locale contract; accessibility structure is explicit even before
/// the localized feature composition mounts.
pub fn boot_accessibility(progress: &Progress, copy: &Copy) -> Vec<AccessibilityNode> {
    if progress.failure().is_some() || !progress.failed_entries().is_empty() {
        return vec![AccessibilityNode {
            role: SemanticRole::Alert,
            label: copy.failed.clone(),
            copy_key: None,
            live: Some(LiveRegion::Assertive),
            value_now: None,
            value_max: None,
        }];
    }
    vec![AccessibilityNode {
        role: SemanticRole::ProgressBar,
        label: SharedString::from(copy.loading.to_string()),
        copy_key: None,
        live: Some(LiveRegion::Polite),
        value_now: Some(progress.arc_degrees()),
        value_max: Some(288),
    }]
}

#[cfg(test)]
mod composition_tests {
    use super::*;

    #[test]
    fn composition_installs_shell_and_chat_slots() {
        let mut app = BrowserClientComposition::new();
        app.activate();
        assert!(matches!(
            app.status,
            BrowserCompositionStatus::Active | BrowserCompositionStatus::Failed(_)
        ));
        assert!(
            app.context
                .diagnostics()
                .iter()
                .any(|row| row.contains("ui-chat installed"))
        );
    }

    #[test]
    fn activation_consumes_the_boot_deep_link_exactly_once() {
        let app = BrowserApp::with_location_text(
            "https://page.test/mount/",
            "https://page.test/mount/#/workspace/ws",
            "{}",
        )
        .unwrap();
        let mut composition = BrowserClientComposition::new();
        composition.attach_boot_app(app);
        composition.activate();
        assert_eq!(
            composition
                .initial_route()
                .and_then(InitialRoute::workspace_id),
            Some("ws")
        );
        assert!(
            composition
                .boot_app()
                .is_some_and(|app| app.initial_route().is_none())
        );
    }

    #[test]
    fn unmanifested_plugins_are_rejected() {
        let mut app = BrowserClientComposition::new();
        assert!(static_plugin("not-a-manifest-row", |_| Ok(PluginActivation::default())).is_err());
        let plugin = BrowserPlugin {
            id: "not-a-manifest-row".into(),
            inject: Vec::new(),
            provides: Vec::new(),
            apply: Rc::new(|_| Ok(PluginActivation::default())),
        };
        assert!(app.register_plugin(plugin).is_err());
    }
}

#[cfg(test)]
mod boot_app_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn app_uses_injected_bases_for_api_socket_and_assets() {
        let app = BrowserApp::from_wire(
            "https://page.test/mount/",
            &json!({
                "apiBase": "api",
                "streamBaseUrl": "https://host.test/backend/",
                "assetBase": "https://cdn.test/static/"
            }),
        )
        .unwrap();
        assert_eq!(
            app.api_url("workspaceFiles/read").unwrap(),
            "https://page.test/mount/api/workspaceFiles/read"
        );
        assert_eq!(
            app.gateway_mux_url().unwrap(),
            "wss://host.test/backend/api/remote.mux"
        );
        assert_eq!(
            app.asset_url("plugins/pkg/assets/icon.png").unwrap(),
            "https://cdn.test/static/plugins/pkg/assets/icon.png"
        );
    }

    #[test]
    fn explicit_websocket_base_wins_over_stream_base() {
        let app = BrowserApp::from_wire(
            "https://page.test/",
            &json!({
                "streamBaseUrl": "https://host.test/ignored/",
                "webSocketBase": "wss://socket.test/custom/"
            }),
        )
        .unwrap();
        assert_eq!(
            app.gateway_mux_url().unwrap(),
            "wss://socket.test/custom/api/remote.mux"
        );
    }

    #[test]
    fn host_route_wins_and_url_route_is_consumed_once() {
        let injected = BrowserApp::with_location_wire(
            "https://page.test/",
            "https://page.test/?workspace=url&session=url-session",
            &json!({"initialRoute":{"kind":"workspace","workspaceId":"host"}}),
        )
        .unwrap();
        assert_eq!(
            injected
                .initial_route()
                .and_then(InitialRoute::workspace_id),
            Some("host")
        );

        let mut linked = BrowserApp::with_location_wire(
            "https://page.test/",
            "https://page.test/?workspace=url&session=url-session",
            &json!({}),
        )
        .unwrap();
        assert_eq!(
            linked.consume_initial_route(),
            Some(InitialRoute::Session {
                workspace_id: Some("url".into()),
                session_id: "url-session".into(),
            })
        );
        assert_eq!(linked.consume_initial_route(), None);
    }

    #[test]
    fn boot_asset_resolver_feeds_the_existing_transport_seam() {
        let app = BrowserApp::from_wire("https://page.test/mount/", &json!({"assetBase":"assets"}))
            .unwrap();
        let hooks: TransportHooks<(), BootAssetResolver> = app.transport_hooks();
        assert!(hooks.load_bundle.is_none());
        assert_eq!(
            hooks
                .resolve_asset
                .unwrap()
                .resolve("plugins/pkg/assets/icon.svg")
                .unwrap(),
            "https://page.test/mount/assets/plugins/pkg/assets/icon.svg"
        );
    }

    #[test]
    fn text_boot_input_preserves_the_generated_asset_manifest() {
        let text = r#"{"apiBase":"api","assetManifest":{"glue_js":"app.js","wasm":"app.wasm","css":["app.css"]}}"#;
        let app = BrowserApp::with_location_text(
            "https://page.test/mount/",
            "https://page.test/mount/#/workspace/w",
            text,
        )
        .unwrap();
        assert_eq!(app.unary_channel(), "https://page.test/mount/api");
        assert_eq!(
            app.asset_manifest().unwrap().css,
            vec!["app.css".to_owned()]
        );
        assert_eq!(
            app.initial_route().and_then(InitialRoute::workspace_id),
            Some("w")
        );
    }

    #[test]
    fn malformed_boot_input_fails_before_application_state_exists() {
        assert!(
            BrowserApp::from_wire("https://page.test/", &json!({"apiBase":"javascript:bad"}))
                .is_err()
        );
        assert!(
            BrowserApp::with_location_wire(
                "https://page.test/",
                "https://page.test/?workspace=a&workspaceId=b",
                &json!({}),
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod accessibility_tests {
    use super::*;
    use crate::units::u143c::State;
    use dsh_ui_prelude::Locale;

    #[test]
    fn localized_navigation_label_is_semantic_metadata() {
        let localizer = BrowserLocalizer::new(Locale::Zh);
        let node = navigation_accessibility(&localizer);
        assert_eq!(node.role.aria_role(), "navigation");
        assert_eq!(node.label, "轮次导航");
        assert_eq!(node.copy_key, Some(BrowserCopyKey::TurnNavigationLabel));
    }

    #[test]
    fn boot_progress_and_failure_have_distinct_live_semantics() {
        let mut progress = Progress::default();
        progress.set_total(2);
        progress.update("a".into(), State::Active);
        let copy = Copy::default();
        let loading = boot_accessibility(&progress, &copy);
        assert_eq!(loading[0].role, SemanticRole::ProgressBar);
        assert_eq!(loading[0].live, Some(LiveRegion::Polite));
        assert_eq!(loading[0].value_now, Some(180));
        progress.fail("failed".into());
        let failure = boot_accessibility(&progress, &copy);
        assert_eq!(failure[0].role, SemanticRole::Alert);
        assert_eq!(failure[0].live, Some(LiveRegion::Assertive));
    }
}
