//! Embedded composition data for the shipped web-app bundle.

mod startup;
pub use startup::*;

pub const NAME: &str = "@deepseek-ai/dsh-web-app";
pub const PATCHES: &[(&str, &str)] = &[
    (
        "cordis.patch.yml",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../packages/bundle/web-app/cordis.patch.yml"
        )),
    ),
    (
        "presets/standard.patch.yml",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../packages/bundle/web-app/presets/standard.patch.yml"
        )),
    ),
    (
        "presets/ptc.patch.yml",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../packages/bundle/web-app/presets/ptc.patch.yml"
        )),
    ),
    (
        "presets/minimal.patch.yml",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../packages/bundle/web-app/presets/minimal.patch.yml"
        )),
    ),
    (
        "presets/cordis.patch.yml",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../packages/bundle/web-app/presets/cordis.patch.yml"
        )),
    ),
];
