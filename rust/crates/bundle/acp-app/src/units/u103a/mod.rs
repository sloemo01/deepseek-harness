//! Embedded composition data and startup behavior for the shipped acp-app bundle.

mod startup;
pub use startup::*;

pub const NAME: &str = "@deepseek-ai/dsh-acp-app";
pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/acp-app/cordis.patch.yml"
    )),
)];
