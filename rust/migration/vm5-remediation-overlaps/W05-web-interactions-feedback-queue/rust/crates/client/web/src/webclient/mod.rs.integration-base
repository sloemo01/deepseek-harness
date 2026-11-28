//! Platform-neutral browser-client boot and application state.

pub mod app;
pub mod boot;

pub use app::{BootAssetResolver, BrowserApp};
pub use boot::{
    BOOT_CONFIG_GLOBAL, BootConfig, BootConfigError, DEFAULT_API_BASE, DEFAULT_ASSET_BASE,
    GATEWAY_MUX_PATH, InitialRoute, ResolvedBootConfig, api_url_for_endpoint,
    asset_url_for_reference, boot_config_from_globals, parse_boot_config,
    parse_initial_route_location, resolve_boot_config, websocket_url_for_path,
};
