//! Platform-neutral browser application boot state.
//!
//! `BrowserApp` is deliberately not a renderer. It owns the validated host
//! configuration and the one-shot initial navigation decision; GPUI, Leptos, or
//! test adapters consume these values and own presentation/composition.

use serde_json::Value;

use super::boot::{
    BootConfig, BootConfigError, InitialRoute, ResolvedBootConfig, api_url_for_endpoint,
    asset_url_for_reference, boot_config_from_globals, parse_boot_config,
    parse_initial_route_location, resolve_boot_config, websocket_url_for_path,
};

/// Transport hooks whose per-field explicit seams win over a pre-injected page transport.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransportHooks<L, R> {
    pub load_bundle: Option<L>,
    pub resolve_asset: Option<R>,
}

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
            pending_initial_route,
        })
    }

    /// Fully resolved host transport and asset bases.
    pub fn boot_config(&self) -> &ResolvedBootConfig {
        &self.boot
    }

    /// The pending initial route without consuming it.
    pub fn initial_route(&self) -> Option<&InitialRoute> {
        self.pending_initial_route.as_ref()
    }

    /// Consume the startup workspace/session route exactly once.
    pub fn consume_initial_route(&mut self) -> Option<InitialRoute> {
        self.pending_initial_route.take()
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

#[cfg(test)]
mod tests {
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
