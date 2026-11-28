//! Embedded composition data for the shipped base bundle.

pub const NAME: &str = "@deepseek-ai/dsh-base";
pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/base/cordis.patch.yml"
    )),
)];
