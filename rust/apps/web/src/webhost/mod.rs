//! Native web host composition support.

pub mod assets;

pub use assets::{
    APPLE_TOUCH_ICON_FILE, BootConfigInjectionHook, ConsumedManifestIcon, FAVICON_DARK_FILE,
    FAVICON_LIGHT_FILE, WEB_ASSET_MANIFEST_FILE, WebAssetError, WebAssetManifest, WebAssets,
    WebIconPurpose, WebManifestIcon, boot_config_injection, boot_config_injection_hook,
    host_boot_config, load_web_assets, oracle_web_asset_manifest, parse_icon_sizes,
    parse_web_asset_manifest, prepend_boot_config_injection, register_boot_config_injection,
    validate_fixed_favicons, validate_index_asset_links,
};
