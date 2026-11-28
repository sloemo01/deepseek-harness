//! External stylesheet artifact contract and inline-style rejection.
//!
//! `boot.ts` in the TypeScript shell imports `base.css`; the web entry imports
//! the theme brand stylesheet, and the theme client imports the design-token
//! stylesheets. Those imports are compile-time assets. Runtime `style`
//! injection rows are therefore a product-boot contract violation in the
//! native clone, not behavior to reproduce.

use crate::units::u143c::{IndexInjection, validate_no_inline_style_rows};

pub use crate::units::u143c::InlineStyleViolation;

/// One compile-time stylesheet input that must reach the emitted asset graph.
///
/// `source` is the TypeScript module-graph identity being cloned. `native_source`
/// is the byte-for-byte Rust-owned input consumed by `dsh-web-build`; for
/// component styles invented by the native Leptos adapter the two identities
/// intentionally coincide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StylesheetAsset {
    pub source: &'static str,
    pub native_source: &'static str,
    pub owner: &'static str,
}

macro_rules! stylesheet {
    ($source:literal, $native:literal, $owner:literal) => {
        StylesheetAsset {
            source: $source,
            native_source: $native,
            owner: $owner,
        }
    };
}

pub const BRAND_FONT_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/brand-font.css",
    "crates/client/ui-core/assets/theme/brand-font.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const BASE_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/web/src/base.css",
    "crates/client/web/assets/base.css",
    "@deepseek-ai/dsh-client-web"
);
pub const THEME_BASE_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/base.css",
    "crates/client/ui-core/assets/theme/base.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const THEME_CORNER_SHAPE_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/corner-shape.css",
    "crates/client/ui-core/assets/theme/corner-shape.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const THEME_DESIGN_PLATFORM_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/design-platform.css",
    "crates/client/ui-core/assets/theme/design-platform.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const THEME_FOCUS_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/focus.css",
    "crates/client/ui-core/assets/theme/focus.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const THEME_ONBOARDING_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/onboarding.css",
    "crates/client/ui-core/assets/theme/onboarding.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const THEME_SCROLLBAR_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/scrollbar.css",
    "crates/client/ui-core/assets/theme/scrollbar.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const THEME_GRADIENT_SHADOW_TEXT_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/gradient-shadow-text.css",
    "crates/client/ui-core/assets/theme/gradient-shadow-text.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const THEME_SHIKI_STYLESHEET: StylesheetAsset = stylesheet!(
    "packages/client/ui-theme/src/styles/shiki.css",
    "crates/client/ui-core/assets/theme/shiki.css",
    "@deepseek-ai/dsh-client-ui-theme"
);
pub const LEPTOS_FOUNDATION_STYLESHEET: StylesheetAsset = stylesheet!(
    "crates/client/ui-leptos/src/primitives/foundation.css",
    "crates/client/ui-leptos/src/primitives/foundation.css",
    "dsh-client-ui-leptos"
);
pub const LEPTOS_SHELL_STYLESHEET: StylesheetAsset = stylesheet!(
    "crates/client/ui-leptos/src/shell/shell.css",
    "crates/client/ui-leptos/src/shell/shell.css",
    "dsh-client-ui-leptos"
);

/// Inputs in the same cascade order as the oracle entry/module graph, followed
/// by the native component-only sheets. The table is closed and immutable.
pub const REQUIRED_STYLESHEETS: &[StylesheetAsset] = &[
    BRAND_FONT_STYLESHEET,
    BASE_STYLESHEET,
    THEME_BASE_STYLESHEET,
    THEME_CORNER_SHAPE_STYLESHEET,
    THEME_DESIGN_PLATFORM_STYLESHEET,
    THEME_FOCUS_STYLESHEET,
    THEME_ONBOARDING_STYLESHEET,
    THEME_SCROLLBAR_STYLESHEET,
    THEME_GRADIENT_SHADOW_TEXT_STYLESHEET,
    THEME_SHIKI_STYLESHEET,
    LEPTOS_FOUNDATION_STYLESHEET,
    LEPTOS_SHELL_STYLESHEET,
pub const BASE_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "crates/client/ui-leptos/src/base.css",
    owner: "@deepseek-ai/dsh-client-web",
};
pub const BRAND_FONT_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "crates/client/ui-leptos/src/brand-font.css",
    owner: "@deepseek-ai/dsh-client-ui-theme",
};
pub const FOUNDATION_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "crates/client/ui-leptos/src/primitives/foundation.css",
    owner: "dsh-client-ui-leptos",
};
pub const THEME_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "crates/client/ui-leptos/src/theme.css",
    owner: "dsh-client-ui-leptos",
};
pub const SHELL_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "crates/client/ui-leptos/src/shell/shell.css",
    owner: "dsh-client-ui-leptos",
};
pub const GEOMETRY_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "crates/client/ui-leptos/src/geometry.css",
    owner: "dsh-client-ui-leptos",
};
pub const REQUIRED_STYLESHEETS: &[StylesheetAsset] = &[
    BASE_STYLESHEET,
    BRAND_FONT_STYLESHEET,
    FOUNDATION_STYLESHEET,
    THEME_STYLESHEET,
    SHELL_STYLESHEET,
    GEOMETRY_STYLESHEET,
];

/// Validate that a boot table contains no runtime `style` rows. The generic
/// injection interpreter remains wire-compatible for foreign/static workers;
/// the product shell calls this gate before applying a trusted table.
pub fn validate_no_inline_styles(rows: &[IndexInjection]) -> Result<(), InlineStyleViolation> {
    validate_no_inline_style_rows(rows)
}

/// Validate the compile-time asset-input accounting shape. `inputs` are source
/// paths observed by the bundler/native build adapter. The closed input set is
/// exact: missing, additional, or duplicate inputs all fail the artifact build.
pub fn validate_stylesheet_inputs(inputs: &[&str]) -> Result<(), String> {
    if inputs.len() != REQUIRED_STYLESHEETS.len() {
        return Err(format!(
            "web stylesheet artifact: expected exactly {} compile-time inputs, got {}",
            REQUIRED_STYLESHEETS.len(),
            inputs.len()
        ));
    }
    for required in REQUIRED_STYLESHEETS {
        if inputs
            .iter()
            .filter(|input| **input == required.source)
            .count()
            != 1
        {
            return Err(format!(
                "web stylesheet artifact: missing compile-time input {}",
                required.source
            ));
        }
    }
    Ok(())
}

/// Native artifact inputs in cascade order.
pub fn native_stylesheet_inputs() -> impl Iterator<Item = &'static str> {
    REQUIRED_STYLESHEETS
        .iter()
        .map(|stylesheet| stylesheet.native_source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_style_rows_are_rejected_before_product_boot() {
        let rows = [IndexInjection::Style {
            text: "body{}".into(),
        }];
        let error = validate_no_inline_styles(&rows).unwrap_err();
        assert_eq!(error.row, 0);
        assert_eq!(error.bytes, 6);
        assert!(error.to_string().contains("external CSS artifact"));
    }

    #[test]
    fn declared_stylesheet_inputs_are_exactly_accounted() {
        let inputs = REQUIRED_STYLESHEETS
            .iter()
            .map(|stylesheet| stylesheet.source)
            .collect::<Vec<_>>();
        validate_stylesheet_inputs(&inputs).unwrap();
        assert!(
            validate_stylesheet_inputs(&inputs[..inputs.len() - 1])
        validate_stylesheet_inputs(&[
            "crates/client/ui-leptos/src/base.css",
            "crates/client/ui-leptos/src/brand-font.css",
            "crates/client/ui-leptos/src/primitives/foundation.css",
            "crates/client/ui-leptos/src/theme.css",
            "crates/client/ui-leptos/src/shell/shell.css",
            "crates/client/ui-leptos/src/geometry.css",
        ])
        .unwrap();
        assert!(
            validate_stylesheet_inputs(&["crates/client/ui-leptos/src/base.css"])
                .unwrap_err()
                .contains("expected exactly")
        );
        let mut extra = inputs.clone();
        extra.push("extra.css");
        assert!(validate_stylesheet_inputs(&extra).is_err());
    }

    #[test]
    fn oracle_imports_are_mapped_to_native_owned_inputs() {
        let native = native_stylesheet_inputs().collect::<Vec<_>>();
        assert_eq!(native.len(), REQUIRED_STYLESHEETS.len());
        assert!(native.contains(&"crates/client/web/assets/base.css"));
        assert!(native.contains(&"crates/client/ui-core/assets/theme/design-platform.css"));
        assert!(native.contains(&"crates/client/ui-leptos/src/shell/shell.css"));
    }
}
