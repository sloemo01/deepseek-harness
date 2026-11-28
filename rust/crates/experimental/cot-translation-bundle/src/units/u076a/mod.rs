//! Optional reasoning translation composition layer.
//!
//! The oracle `src/index.ts` is intentionally an empty module (`export {}`):
//! importing it installs no runtime code and exposes no JavaScript API. The
//! bundle's externally visible behavior is instead the adjacent
//! `cordis.patch.yml`, which inserts the translator service and its client UI
//! consumer with Bing as the default provider and `auto` as the target
//! language. [`PATCHES`] preserves that composition layer verbatim in the same
//! shape used by the native profile composer for embedded bundles, while
//! [`INSERT_OPERATION`] exposes the same static rows in decoded form.
//!
//! The oracle `tsdown.config.ts` is build tooling rather than runtime behavior.
//! Cargo replaces tsdown in the Rust rewrite, so there is no JavaScript bundle
//! step to reproduce. The `TSDOWN_*` constants retain the exact published
//! artifact contract as migration evidence for integration coverage checks.
//!
//! Plugin discovery and detail rendering also depend on package-adjacent static
//! data rather than the empty module. [`assets`] embeds the icon, locale JSON,
//! detail Markdown, and preview images byte-for-byte; [`locale`] exposes the
//! decoded localized metadata catalog.

pub mod assets;
pub mod locale;

/// Exact npm package name used in profile bundle lists.
pub const NAME: &str = "@deepseek-ai/dsh-experimental-cot-translation-bundle";

/// One plugin row in the bundle patch's `insert` operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InsertedPlugin {
    /// Loader row identifier.
    pub id: &'static str,
    /// Plugin package name loaded for the row.
    pub name: &'static str,
    /// Static configuration keys in source order. The empty slice means the
    /// oracle row declares no `config` object.
    pub config: &'static [(&'static str, &'static str)],
}

/// Rows of the patch's single top-level `insert` operation, in source order.
pub const INSERT_OPERATION: &[InsertedPlugin] = &[
    InsertedPlugin {
        id: "translator",
        name: "@deepseek-ai/dsh-experimental-translator",
        config: &[],
    },
    InsertedPlugin {
        id: "cot-translation",
        name: "@deepseek-ai/dsh-experimental-client-ui-cot-translation",
        config: &[("provider", "bing"), ("targetLanguage", "auto")],
    },
];

/// Bundle patch files in the order declared by the package manifest's
/// `dsh.bundle.patch` field, with file contents preserved verbatim.
pub const PATCHES: &[(&str, &str)] = &[(
    "cordis.patch.yml",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../packages/experimental/cot-translation-bundle/cordis.patch.yml"
    )),
)];

/// Entries passed to tsdown, verbatim from the oracle configuration.
pub const TSDOWN_ENTRIES: &[&str] = &["lib/types/index.js"];

/// Output directory passed to tsdown.
pub const TSDOWN_OUT_DIR: &str = "lib";

/// JavaScript module formats produced by the oracle package build.
pub const TSDOWN_FORMATS: &[&str] = &["esm"];

/// Runtime platform passed to tsdown.
pub const TSDOWN_PLATFORM: &str = "node";

/// JavaScript language target passed to tsdown.
pub const TSDOWN_TARGET: &str = "es2024";

/// Whether tsdown used a fixed output extension.
pub const TSDOWN_FIXED_EXTENSION: bool = false;

/// Whether tsdown emitted declaration files.
pub const TSDOWN_DTS: bool = false;

/// Whether tsdown cleaned the output directory before building.
pub const TSDOWN_CLEAN: bool = false;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_patch_is_preserved_verbatim() {
        assert_eq!(PATCHES.len(), 1);
        assert_eq!(PATCHES[0].0, "cordis.patch.yml");
        assert_eq!(
            PATCHES[0].1,
            "- insert:\n    - id: translator\n      name: '@deepseek-ai/dsh-experimental-translator'\n    - id: cot-translation\n      name: '@deepseek-ai/dsh-experimental-client-ui-cot-translation'\n      config:\n        provider: bing\n        targetLanguage: auto\n"
        );
    }

    #[test]
    fn decoded_insert_operation_matches_the_patch_rows() {
        assert_eq!(
            INSERT_OPERATION,
            [
                InsertedPlugin {
                    id: "translator",
                    name: "@deepseek-ai/dsh-experimental-translator",
                    config: &[],
                },
                InsertedPlugin {
                    id: "cot-translation",
                    name: "@deepseek-ai/dsh-experimental-client-ui-cot-translation",
                    config: &[("provider", "bing"), ("targetLanguage", "auto")],
                },
            ]
        );
        for row in INSERT_OPERATION {
            assert!(PATCHES[0].1.contains(&format!("- id: {}", row.id)));
            assert!(PATCHES[0].1.contains(&format!("name: '{}'", row.name)));
            for (key, value) in row.config {
                assert!(PATCHES[0].1.contains(&format!("{key}: {value}")));
            }
        }
    }

    #[test]
    fn tsdown_contract_matches_the_oracle_configuration() {
        assert_eq!(TSDOWN_ENTRIES, ["lib/types/index.js"]);
        assert_eq!(TSDOWN_OUT_DIR, "lib");
        assert_eq!(TSDOWN_FORMATS, ["esm"]);
        assert_eq!(TSDOWN_PLATFORM, "node");
        assert_eq!(TSDOWN_TARGET, "es2024");
        assert!(!TSDOWN_FIXED_EXTENSION);
        assert!(!TSDOWN_DTS);
        assert!(!TSDOWN_CLEAN);
    }
}
