//! Migration unit `u100a`: shared `dsh` core profile bundle.
//!
//! The TypeScript module intentionally exports no runtime API. Its substance is
//! the package-adjacent `cordis.patch.yml`, which the native profile composer
//! resolves through the bundle manifest's `dsh.bundle.patch` field. Keeping this
//! unit empty is therefore the behaviorally correct port rather than a missing
//! implementation: there is no JavaScript function, class, service, or side
//! effect in the oracle module to reproduce.
//!
//! Native integration must not invent a second composition source here. It
//! should load the declarative patch at profile-composition time and treat this
//! crate as the stable Rust home for any future runtime glue explicitly added
//! to the upstream bundle contract.

pub const NAME: &str = "@deepseek-ai/dsh-base";

pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/bundle/base/cordis.patch.yml"
    )),
)];
