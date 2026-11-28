//! External stylesheet artifact contract and inline-style rejection.
//!
//! `boot.ts` in the TypeScript shell imports `base.css`, and the web entry
//! imports the theme brand stylesheet. Those imports are compile-time assets.
//! Runtime `style` injection rows are therefore a product-boot contract
//! violation in the native clone, not behavior to reproduce.

use crate::units::u143c::{IndexInjection, validate_no_inline_style_rows};

pub use crate::units::u143c::InlineStyleViolation;

/// One compile-time stylesheet input that must reach the emitted asset graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StylesheetAsset {
    pub source: &'static str,
    pub owner: &'static str,
}

pub const BASE_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "packages/client/web/src/base.css",
    owner: "@deepseek-ai/dsh-client-web",
};
pub const BRAND_FONT_STYLESHEET: StylesheetAsset = StylesheetAsset {
    source: "packages/client/ui-theme/src/styles/brand-font.css",
    owner: "@deepseek-ai/dsh-client-ui-theme",
};
pub const REQUIRED_STYLESHEETS: &[StylesheetAsset] = &[BASE_STYLESHEET, BRAND_FONT_STYLESHEET];

/// Validate that a boot table contains no runtime `style` rows. The generic
/// injection interpreter remains wire-compatible for foreign/static workers;
/// the product shell calls this gate before applying a trusted table.
pub fn validate_no_inline_styles(rows: &[IndexInjection]) -> Result<(), InlineStyleViolation> {
    validate_no_inline_style_rows(rows)
}

/// Validate the compile-time asset-input accounting shape. `inputs` are source
/// paths observed by the bundler/native build adapter.
pub fn validate_stylesheet_inputs(inputs: &[&str]) -> Result<(), String> {
    for required in REQUIRED_STYLESHEETS {
        if !inputs.iter().any(|input| *input == required.source) {
            return Err(format!(
                "web stylesheet artifact: missing compile-time input {}",
                required.source
            ));
        }
    }
    Ok(())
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
        validate_stylesheet_inputs(&[
            "packages/client/web/src/base.css",
            "packages/client/ui-theme/src/styles/brand-font.css",
        ])
        .unwrap();
        assert!(
            validate_stylesheet_inputs(&["packages/client/web/src/base.css"])
                .unwrap_err()
                .contains("brand-font.css")
        );
    }
}
