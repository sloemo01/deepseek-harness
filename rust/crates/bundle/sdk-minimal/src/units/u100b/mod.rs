//! Migration unit `u100b`: standalone minimal SDK profile bundle.
//!
//! As in the TypeScript oracle, this module carries no runtime interface. The
//! bundle's behavior is entirely declarative in `cordis.patch.yml`, resolved by
//! the profile composer through `dsh.bundle.patch`. No service registration or
//! startup side effect belongs in this unit.

pub const NAME: &str = "@deepseek-ai/dsh-sdk-minimal";

pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/sdk-minimal/cordis.patch.yml"
    )),
)];
