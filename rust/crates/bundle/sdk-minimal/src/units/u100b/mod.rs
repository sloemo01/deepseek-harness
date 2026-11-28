//! Embedded composition data for the shipped sdk-minimal bundle.

pub const NAME: &str = "@deepseek-ai/dsh-sdk-minimal";
pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/sdk-minimal/cordis.patch.yml"
    )),
)];
