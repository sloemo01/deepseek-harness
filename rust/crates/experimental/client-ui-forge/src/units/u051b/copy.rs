//! Locale copy lookup and TypeScript `{name}` interpolation.

use std::fmt::Display;

use crate::units::u048a::locales;

/// Lookup a forge-panel key with the source fallback chain.
pub fn copy(locale: &str, key: &str) -> String {
    locales::copy(locale, key).unwrap_or(key).to_string()
}

/// Replace every `{name}` placeholder. Missing values intentionally keep the
/// placeholder visible, matching the dictionary-driven TypeScript formatter's
/// observable behavior for absent parameters.
pub fn interpolate(template: &str, values: &[(&str, impl Display)]) -> String {
    let mut out = template.to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), &value.to_string());
    }
    out
}

/// Localized copy with substitutions.
pub fn text(locale: &str, key: &str, values: &[(&str, impl Display)]) -> String {
    interpolate(&copy(locale, key), values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_named_values() {
        assert_eq!(
            interpolate("on {commit}", &[("commit", "abc123")]),
            "on abc123"
        );
        assert_eq!(interpolate("on {commit}", &[("other", "x")]), "on {commit}");
    }
}
