//! Embedded composition data and startup implementation for the shipped sdk-app bundle.

mod startup;
mod stdin;

pub use startup::{
    Config, INJECT, PLUGIN_NAME, SDK_APP_STARTUP_PLUGIN, SDK_APP_STARTUP_SERVICE, SdkStartup,
    apply, config_from_json, parse_sdk_args, register_sdk_app_startup, sdk_help,
};
pub use stdin::{StdinEof, stdin_eof};

pub const NAME: &str = "@deepseek-ai/dsh-sdk-app";
pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/sdk-app/cordis.patch.yml"
    )),
)];
