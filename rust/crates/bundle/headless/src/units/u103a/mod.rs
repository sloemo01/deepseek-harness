//! Embedded composition data for the shipped headless bundle.

pub const NAME: &str = "@deepseek-ai/dsh-headless";
pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/headless/cordis.patch.yml"
    )),
)];
