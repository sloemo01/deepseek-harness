//! Locale lookup and brace interpolation used by the migrated forge controls.

use crate::units::u048a::locales;

/// Replace every `{name}` placeholder in insertion-independent fashion.
pub fn interpolate(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (name, value) in values {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// Localized copy, falling back to the key exactly as the TypeScript `t` boundary does
/// when a dictionary entry is absent.
pub fn copy(locale: &str, key: &str) -> String {
    locales::copy(locale, key).unwrap_or(key).to_string()
}

/// Localized copy with named interpolation values.
pub fn copy_values(locale: &str, key: &str, values: &[(&str, &str)]) -> String {
    interpolate(&copy(locale, key), values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_named_values() {
        assert_eq!(
            copy_values("en", "fold.more", &[("count", "4")]),
            "Show 4 more"
        );
        assert_eq!(interpolate("{a}{b}{a}", &[("a", "x"), ("b", "y")]), "xyx");
    }
}
