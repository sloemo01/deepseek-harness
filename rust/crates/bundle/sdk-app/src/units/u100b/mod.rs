//! Embedded composition data for the shipped sdk-app bundle.

pub const NAME: &str = "@deepseek-ai/dsh-sdk-app";
pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/sdk-app/cordis.patch.yml"
    )),
)];
